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
