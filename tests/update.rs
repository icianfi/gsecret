//! `gsecret update` end to end: wiremock stands in for GitHub through the
//! debug-only `GSECRET_GITHUB_API_URL`, and the cache lives in a temp dir.

use assert_cmd::Command;
use serde_json::json;
use std::path::PathBuf;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const LATEST: &str = "/repos/icianfi/gsecret/releases/latest";

struct Env {
    dir: tempfile::TempDir,
    api: String,
}

impl Env {
    fn new(server: &MockServer) -> Env {
        Env {
            dir: tempfile::tempdir().unwrap(),
            api: server.uri(),
        }
    }

    fn cmd(&self) -> Command {
        let mut c = Command::cargo_bin("gsecret").unwrap();
        c.env("GSECRET_CONFIG_DIR", self.dir.path())
            .env("GSECRET_GITHUB_API_URL", &self.api)
            .env_remove("GSECRET_NO_UPDATE_CHECK");
        c
    }

    fn cache_path(&self) -> PathBuf {
        self.dir.path().join("update-check.json")
    }

    fn cache(&self) -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(self.cache_path()).unwrap()).unwrap()
    }
}

async fn release(server: &MockServer, tag: &str) {
    Mock::given(method("GET"))
        .and(path(LATEST))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"tag_name": tag})))
        .mount(server)
        .await;
}

fn out(o: &std::process::Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&o.stdout),
        String::from_utf8_lossy(&o.stderr)
    )
}

#[tokio::test]
async fn check_reports_a_newer_release() {
    let server = MockServer::start().await;
    release(&server, "v99.0.0").await;
    let env = Env::new(&server);
    let o = env.cmd().args(["update", "--check"]).output().unwrap();
    assert!(o.status.success(), "{}", out(&o));
    assert!(
        out(&o).contains(&format!("Update available: v{CURRENT} -> v99.0.0")),
        "{}",
        out(&o)
    );
    assert_eq!(env.cache()["latest_version"], "99.0.0");
    let request = &server.received_requests().await.unwrap()[0];
    let ua = request.headers.get("user-agent").unwrap().to_str().unwrap();
    assert_eq!(ua, format!("gsecret/{CURRENT}"));
}

#[tokio::test]
async fn check_says_latest_when_equal() {
    let server = MockServer::start().await;
    release(&server, &format!("v{CURRENT}")).await;
    let env = Env::new(&server);
    let o = env.cmd().args(["update", "--check"]).output().unwrap();
    assert!(o.status.success(), "{}", out(&o));
    assert!(
        out(&o).contains("already the latest version"),
        "{}",
        out(&o)
    );
}

#[tokio::test]
async fn odd_tag_is_never_newer() {
    let server = MockServer::start().await;
    release(&server, "v1000.0.0-rc1").await;
    let env = Env::new(&server);
    let o = env.cmd().args(["update", "--check"]).output().unwrap();
    assert!(o.status.success(), "{}", out(&o));
    assert!(
        out(&o).contains("already the latest version"),
        "{}",
        out(&o)
    );
}

#[tokio::test]
async fn check_failure_records_failed_at_and_keeps_version() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(LATEST))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let env = Env::new(&server);
    std::fs::write(
        env.cache_path(),
        r#"{"latest_version":"99.0.0","checked_at":5}"#,
    )
    .unwrap();
    let o = env.cmd().args(["update", "--check"]).output().unwrap();
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    assert!(out(&o).contains("500"), "{}", out(&o));
    let cache = env.cache();
    assert_eq!(cache["latest_version"], "99.0.0");
    assert_eq!(cache["checked_at"], 5);
    assert!(cache["failed_at"].as_u64().unwrap() > 5);
}

#[tokio::test]
async fn background_check_is_silent() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(LATEST))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let env = Env::new(&server);
    let o = env
        .cmd()
        .args(["update", "--check", "--background"])
        .output()
        .unwrap();
    assert!(o.status.success());
    assert!(o.stdout.is_empty() && o.stderr.is_empty(), "{}", out(&o));
    assert!(env.cache()["failed_at"].as_u64().is_some());
}

#[tokio::test]
async fn debug_build_without_url_refuses() {
    let server = MockServer::start().await;
    release(&server, "v99.0.0").await;
    let env = Env::new(&server);
    let o = env
        .cmd()
        .env_remove("GSECRET_GITHUB_API_URL")
        .args(["update", "--check"])
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2), "{}", out(&o));
    assert!(out(&o).contains("GSECRET_GITHUB_API_URL"), "{}", out(&o));
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn no_release_yet_is_explained() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path(LATEST))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;
    let env = Env::new(&server);
    let o = env.cmd().args(["update", "--check"]).output().unwrap();
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    assert!(out(&o).contains("no published releases"), "{}", out(&o));
}

// ---- installing ---------------------------------------------------------------
//
// Each test runs a copy of the binary from a temp `bin/`, so the file `update`
// replaces is the copy. PATH holds only a temp dir for fakes and the system
// directories, so a real `gh` is never found unless a test puts a fake one there.

const NEW: &str = "99.0.0";

fn slug() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "macos-arm64",
        ("macos", "x86_64") => "macos-intel",
        ("linux", "x86_64") => "linux-amd64",
        ("linux", "aarch64") => "linux-arm64",
        other => panic!("no release for {other:?}"),
    }
}

fn asset() -> String {
    format!("gsecret-{}-v{NEW}.tar.gz", slug())
}

fn download_path(file: &str) -> String {
    format!("/icianfi/gsecret/releases/download/v{NEW}/{file}")
}

fn chmod_x(path: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// A release archive whose `gsecret` is a script printing `version_line`,
/// plus any extra files.
fn archive(version_line: &str, extra: &[&str]) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("gsecret");
    std::fs::write(&bin, format!("#!/bin/sh\necho '{version_line}'\n")).unwrap();
    chmod_x(&bin);
    let mut names = vec!["gsecret".to_string()];
    for e in extra {
        std::fs::write(dir.path().join(e), "x").unwrap();
        names.push((*e).to_string());
    }
    let out = dir.path().join("a.tar.gz");
    let status = std::process::Command::new("tar")
        .arg("-czf")
        .arg(&out)
        .arg("-C")
        .arg(dir.path())
        .args(&names)
        .status()
        .unwrap();
    assert!(status.success());
    std::fs::read(out).unwrap()
}

fn sha256_line(bytes: &[u8]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("f");
    std::fs::write(&f, bytes).unwrap();
    let o = std::process::Command::new("sh")
        .arg("-c")
        .arg("command -v sha256sum >/dev/null && sha256sum \"$1\" || shasum -a 256 \"$1\"")
        .arg("sh")
        .arg(&f)
        .output()
        .unwrap();
    let hex = String::from_utf8(o.stdout).unwrap();
    format!("{}  {}\n", hex.split_whitespace().next().unwrap(), asset())
}

struct Install {
    env: Env,
    dir: tempfile::TempDir,
    exe: PathBuf,
}

impl Install {
    /// `under` is where the copy goes, relative to the temp dir.
    async fn new(server: &MockServer, under: &str) -> Install {
        release(server, &format!("v{NEW}")).await;
        let env = Env::new(server);
        let dir = tempfile::tempdir().unwrap();
        let bindir = dir.path().join(under);
        std::fs::create_dir_all(&bindir).unwrap();
        std::fs::create_dir_all(dir.path().join("fakes")).unwrap();
        let exe = bindir.join("gsecret");
        std::fs::copy(assert_cmd::cargo::cargo_bin("gsecret"), &exe).unwrap();
        chmod_x(&exe);
        Install { env, dir, exe }
    }

    async fn serve(&self, server: &MockServer, archive: Vec<u8>, sha: String) {
        Mock::given(method("GET"))
            .and(path(download_path(&asset())))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(archive))
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path(download_path(&format!("{}.sha256", asset()))))
            .respond_with(ResponseTemplate::new(200).set_body_string(sha))
            .mount(server)
            .await;
    }

    fn fake(&self, name: &str, script: &str) {
        let f = self.dir.path().join("fakes").join(name);
        std::fs::write(&f, format!("#!/bin/sh\n{script}\n")).unwrap();
        chmod_x(&f);
    }

    fn run(&self) -> std::process::Output {
        Command::new(&self.exe)
            .arg("update")
            .env("GSECRET_CONFIG_DIR", self.env.dir.path())
            .env("GSECRET_GITHUB_API_URL", &self.env.api)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", self.dir.path().join("fakes").display()),
            )
            .env("CARGO_HOME", self.dir.path().join("cargo"))
            .env_remove("GSECRET_NO_UPDATE_CHECK")
            .output()
            .unwrap()
    }

    fn bytes(&self) -> Vec<u8> {
        std::fs::read(&self.exe).unwrap()
    }

    fn assert_untouched(&self, before: &[u8], o: &std::process::Output) {
        assert_eq!(o.status.code(), Some(1), "{}", out(o));
        assert!(self.bytes() == before, "the binary changed");
        let leftovers: Vec<_> = std::fs::read_dir(self.exe.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(leftovers, vec![std::ffi::OsString::from("gsecret")]);
    }
}

#[tokio::test]
async fn update_installs_a_verified_release() {
    let server = MockServer::start().await;
    let i = Install::new(&server, "bin").await;
    let a = archive(&format!("gsecret {NEW}"), &[]);
    let sha = sha256_line(&a);
    i.serve(&server, a, sha).await;
    let o = i.run();
    assert!(o.status.success(), "{}", out(&o));
    assert!(
        out(&o).contains(&format!("Updated gsecret v{CURRENT} -> v{NEW}.")),
        "{}",
        out(&o)
    );
    assert!(out(&o).contains("gh attestation verify"), "{}", out(&o));
    let v = std::process::Command::new(&i.exe)
        .arg("--version")
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&v.stdout).trim(),
        format!("gsecret {NEW}")
    );
    let entries = std::fs::read_dir(i.exe.parent().unwrap()).unwrap().count();
    assert_eq!(entries, 1, "a temporary file was left behind");
}

#[tokio::test]
async fn sha256_mismatch_leaves_the_binary() {
    let server = MockServer::start().await;
    let i = Install::new(&server, "bin").await;
    let a = archive(&format!("gsecret {NEW}"), &[]);
    let sha = sha256_line(b"something else");
    i.serve(&server, a, sha).await;
    let before = i.bytes();
    let o = i.run();
    i.assert_untouched(&before, &o);
    assert!(out(&o).contains("sha256"), "{}", out(&o));
}

#[tokio::test]
async fn archive_with_extra_file_is_refused() {
    let server = MockServer::start().await;
    let i = Install::new(&server, "bin").await;
    let a = archive(&format!("gsecret {NEW}"), &["evil"]);
    let sha = sha256_line(&a);
    i.serve(&server, a, sha).await;
    let before = i.bytes();
    let o = i.run();
    i.assert_untouched(&before, &o);
    assert!(out(&o).contains("not just gsecret"), "{}", out(&o));
}

#[tokio::test]
async fn archive_with_wrong_version_is_refused() {
    let server = MockServer::start().await;
    let i = Install::new(&server, "bin").await;
    let a = archive("gsecret 98.0.0", &[]);
    let sha = sha256_line(&a);
    i.serve(&server, a, sha).await;
    let before = i.bytes();
    let o = i.run();
    i.assert_untouched(&before, &o);
    assert!(out(&o).contains("98.0.0"), "{}", out(&o));
}

#[tokio::test]
async fn failing_attestation_is_refused() {
    let server = MockServer::start().await;
    let i = Install::new(&server, "bin").await;
    let a = archive(&format!("gsecret {NEW}"), &[]);
    let sha = sha256_line(&a);
    i.serve(&server, a, sha).await;
    i.fake("gh", "[ \"$1\" = auth ] && exit 0\nexit 1");
    let before = i.bytes();
    let o = i.run();
    i.assert_untouched(&before, &o);
    assert!(out(&o).contains("attestation"), "{}", out(&o));
}

#[tokio::test]
async fn passing_attestation_is_reported() {
    let server = MockServer::start().await;
    let i = Install::new(&server, "bin").await;
    let a = archive(&format!("gsecret {NEW}"), &[]);
    let sha = sha256_line(&a);
    i.serve(&server, a, sha).await;
    let log = i.dir.path().join("gh.log");
    i.fake("gh", &format!("echo \"$@\" >> '{}'\nexit 0", log.display()));
    let o = i.run();
    assert!(o.status.success(), "{}", out(&o));
    assert!(
        out(&o).contains("Build attestation verified"),
        "{}",
        out(&o)
    );
    let calls = std::fs::read_to_string(log).unwrap();
    assert!(calls.contains("attestation verify"), "{calls}");
    assert!(calls.contains("--repo icianfi/gsecret"), "{calls}");
}

#[tokio::test]
async fn redirect_to_other_host_fails() {
    let server = MockServer::start().await;
    let i = Install::new(&server, "bin").await;
    Mock::given(method("GET"))
        .and(path(download_path(&asset())))
        .respond_with(
            ResponseTemplate::new(302).insert_header("location", "https://example.invalid/x"),
        )
        .mount(&server)
        .await;
    let before = i.bytes();
    let o = i.run();
    i.assert_untouched(&before, &o);
    assert!(
        out(&o).contains("refused a redirect to https://example.invalid/x"),
        "{}",
        out(&o)
    );
}

#[tokio::test]
async fn redirect_within_the_test_server_is_followed() {
    let server = MockServer::start().await;
    let i = Install::new(&server, "bin").await;
    let a = archive(&format!("gsecret {NEW}"), &[]);
    let sha = sha256_line(&a);
    Mock::given(method("GET"))
        .and(path(download_path(&asset())))
        .respond_with(ResponseTemplate::new(302).insert_header("location", "/assets/a"))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/assets/a"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(a))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path(download_path(&format!("{}.sha256", asset()))))
        .respond_with(ResponseTemplate::new(200).set_body_string(sha))
        .mount(&server)
        .await;
    let o = i.run();
    assert!(o.status.success(), "{}", out(&o));
}

#[tokio::test]
async fn cargo_install_is_not_replaced() {
    let server = MockServer::start().await;
    let i = Install::new(&server, "cargo/bin").await;
    let before = i.bytes();
    let o = i.run();
    assert_eq!(o.status.code(), Some(1), "{}", out(&o));
    assert!(i.bytes() == before);
    assert!(out(&o).contains("cargo install --git"), "{}", out(&o));
}
