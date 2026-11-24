//! The binary end to end: wiremock stands in for Secret Manager, a fake
//! `gcloud` on PATH prints a token, and the config lives in a temp dir.

use assert_cmd::Command;
use serde_json::json;
use std::path::Path;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const BASE: &str = "/v1/projects/p/secrets/s";

struct Env {
    dir: tempfile::TempDir,
    url: String,
}

impl Env {
    fn new(server: &MockServer) -> Env {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let gcloud = bin.join("gcloud");
        std::fs::write(&gcloud, "#!/bin/sh\necho t\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&gcloud, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        std::fs::write(
            dir.path().join("config.toml"),
            "default_account = \"dev\"\n\n[[account]]\nname = \"dev\"\ngcloud_configuration = \"dev\"\nproject = \"p\"\n",
        )
        .unwrap();
        Env {
            dir,
            url: server.uri(),
        }
    }

    fn cmd(&self) -> Command {
        let mut c = Command::cargo_bin("gsecret").unwrap();
        let path = format!(
            "{}:{}",
            self.dir.path().join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        c.env("PATH", path)
            .env("GSECRET_CONFIG_DIR", self.dir.path())
            .env("GSECRET_SECRETMANAGER_URL", &self.url);
        c
    }

    fn config_dir(&self) -> &Path {
        self.dir.path()
    }
}

fn version(n: u64, state: &str) -> serde_json::Value {
    json!({"name": format!("projects/1/secrets/s/versions/{n}"), "state": state, "createTime": "2026-11-17T10:00:00Z"})
}

async fn mount_rotation(server: &MockServer, disable_2_status: u16) {
    Mock::given(method("POST"))
        .and(path(format!("{BASE}:addVersion")))
        .respond_with(ResponseTemplate::new(200).set_body_json(version(4, "ENABLED")))
        .mount(server)
        .await;
    Mock::given(method("GET"))
        .and(path(format!("{BASE}/versions")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"versions":[
            version(4, "ENABLED"), version(3, "ENABLED"), version(2, "ENABLED"), version(1, "DISABLED")
        ]})))
        .mount(server)
        .await;
    for (n, status) in [(3, 200), (2, disable_2_status)] {
        Mock::given(method("POST"))
            .and(path(format!("{BASE}/versions/{n}:disable")))
            .respond_with(ResponseTemplate::new(status).set_body_json(version(n, "DISABLED")))
            .mount(server)
            .await;
    }
}

// The binary blocks; run it off the runtime that serves the mocks
async fn run(mut cmd: Command) -> std::process::Output {
    tokio::task::spawn_blocking(move || cmd.output().unwrap())
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn get_prints_raw_bytes_without_newline() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(format!("{BASE}/versions/latest:access")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "name":"projects/1/secrets/s/versions/2","payload":{"data":"aHVudGVyMg=="}
        })))
        .mount(&server)
        .await;
    let env = Env::new(&server);
    let mut cmd = env.cmd();
    cmd.args(["get", "s"]);
    let out = run(cmd).await;
    assert!(out.status.success(), "{out:?}");
    assert_eq!(out.stdout, b"hunter2");
}

#[tokio::test(flavor = "multi_thread")]
async fn set_reads_stdin_and_reports_versions() {
    let server = MockServer::start().await;
    mount_rotation(&server, 200).await;
    let env = Env::new(&server);
    let mut cmd = env.cmd();
    cmd.args(["set", "s"]).write_stdin("hunter2");
    let out = run(cmd).await;
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{out:?}");
    assert!(stdout.contains("version 4"), "{stdout}");
    assert!(stdout.contains("disabled: 3, 2"), "{stdout}");
    let add = server
        .received_requests()
        .await
        .unwrap()
        .into_iter()
        .find(|r| r.url.path().ends_with(":addVersion"))
        .unwrap();
    let body: serde_json::Value = serde_json::from_slice(&add.body).unwrap();
    assert_eq!(body, json!({"payload":{"data":"aHVudGVyMg=="}}));
}

#[tokio::test(flavor = "multi_thread")]
async fn set_from_file_sends_the_exact_bytes() {
    let server = MockServer::start().await;
    mount_rotation(&server, 200).await;
    let env = Env::new(&server);
    let file = env.config_dir().join("value.bin");
    std::fs::write(&file, b"hunter2\n").unwrap();
    let mut cmd = env.cmd();
    cmd.args(["set", "s", "--keep-previous", "--from-file"])
        .arg(&file);
    let out = run(cmd).await;
    assert!(out.status.success(), "{out:?}");
    let reqs = server.received_requests().await.unwrap();
    assert!(!reqs.iter().any(|r| r.url.path().ends_with(":disable")));
    let body: serde_json::Value = serde_json::from_slice(&reqs[0].body).unwrap();
    // base64 of "hunter2\n"
    assert_eq!(body["payload"]["data"], "aHVudGVyMgo=");
}

#[tokio::test(flavor = "multi_thread")]
async fn set_with_partial_failure_exits_1() {
    let server = MockServer::start().await;
    mount_rotation(&server, 500).await;
    let env = Env::new(&server);
    let mut cmd = env.cmd();
    cmd.args(["set", "s"]).write_stdin("hunter2");
    let out = run(cmd).await;
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(stdout.contains("still enabled: 2"), "{stdout}");
}

#[tokio::test(flavor = "multi_thread")]
async fn json_error_carries_kind() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(404).set_body_json(
            json!({"error":{"code":404,"message":"Secret [s] not found","status":"NOT_FOUND"}}),
        ))
        .mount(&server)
        .await;
    let env = Env::new(&server);
    let mut cmd = env.cmd();
    cmd.args(["versions", "s", "--json"]);
    let out = run(cmd).await;
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["error"]["kind"], "not_found");
}

#[tokio::test(flavor = "multi_thread")]
async fn value_never_appears_in_set_output() {
    let server = MockServer::start().await;
    mount_rotation(&server, 500).await;
    let env = Env::new(&server);
    for json in [false, true] {
        let mut cmd = env.cmd();
        cmd.args(["set", "s"]).write_stdin("hunter2");
        if json {
            cmd.arg("--json");
        }
        let out = run(cmd).await;
        assert!(!String::from_utf8_lossy(&out.stdout).contains("hunter2"));
        assert!(!String::from_utf8_lossy(&out.stderr).contains("hunter2"));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn list_prints_ids_and_json() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/projects/p/secrets"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"secrets":[
            {"name":"projects/p/secrets/b"}, {"name":"projects/p/secrets/a"}
        ]})))
        .mount(&server)
        .await;
    let env = Env::new(&server);
    let mut cmd = env.cmd();
    cmd.arg("list");
    let out = run(cmd).await;
    assert_eq!(String::from_utf8_lossy(&out.stdout), "a\nb\n");
    let mut cmd = env.cmd();
    cmd.args(["list", "--json"]);
    let out = run(cmd).await;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v[0]["id"], "a");
}

#[tokio::test(flavor = "multi_thread")]
async fn unknown_account_exits_2() {
    let server = MockServer::start().await;
    let env = Env::new(&server);
    let mut cmd = env.cmd();
    cmd.args(["--account", "nope", "list"]);
    let out = run(cmd).await;
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("dev"));
}

#[test]
fn account_add_makes_the_first_one_default() {
    let dir = tempfile::tempdir().unwrap();
    let gsecret = || {
        let mut c = Command::cargo_bin("gsecret").unwrap();
        c.env("GSECRET_CONFIG_DIR", dir.path());
        c
    };
    gsecret()
        .args([
            "account",
            "add",
            "dev",
            "--configuration",
            "devcfg",
            "--project",
            "p1",
        ])
        .assert()
        .success();
    gsecret()
        .args([
            "account",
            "add",
            "prod",
            "--configuration",
            "prodcfg",
            "--project",
            "p2",
        ])
        .assert()
        .success();
    let out = gsecret().args(["account", "list"]).output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("devcfg") && stdout.contains("p2"),
        "{stdout}"
    );
    let cfg = std::fs::read_to_string(dir.path().join("config.toml")).unwrap();
    assert!(cfg.contains("default_account = \"dev\""), "{cfg}");
}

#[test]
fn a_value_typed_as_an_argument_is_not_echoed() {
    let dir = tempfile::tempdir().unwrap();
    let out = Command::cargo_bin("gsecret")
        .unwrap()
        .env("GSECRET_CONFIG_DIR", dir.path())
        .args(["set", "s", "hunter2"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(!String::from_utf8_lossy(&out.stderr).contains("hunter2"));
    assert!(!String::from_utf8_lossy(&out.stdout).contains("hunter2"));
}
