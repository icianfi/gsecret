//! `gsecret demo` end to end. Every run gets a config file that does not
//! parse and a PATH with no gcloud on it: the demo must need neither.

use assert_cmd::Command;

struct Env {
    dir: tempfile::TempDir,
}

impl Env {
    fn new() -> Env {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("config.toml"), "not toml [").unwrap();
        std::fs::create_dir(dir.path().join("bin")).unwrap();
        Env { dir }
    }

    fn cmd(&self) -> Command {
        let mut c = Command::cargo_bin("gsecret").unwrap();
        c.env_clear()
            .env("GSECRET_CONFIG_DIR", self.dir.path())
            .env("PATH", self.dir.path().join("bin"))
            .env("HOME", self.dir.path());
        c
    }
}

fn stdout(c: &mut Command) -> Vec<u8> {
    let out = c.output().unwrap();
    assert!(
        out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

#[test]
fn demo_list_prints_the_ids() {
    let env = Env::new();
    let out = stdout(env.cmd().args(["demo", "list"]));
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "api-key\napp-env\ndb-password\nservice-account-json\nsmtp-password\nstripe-webhook-secret\ntls-keystore\n"
    );
}

#[test]
fn demo_versions_json() {
    let env = Env::new();
    let out = stdout(env.cmd().args(["demo", "versions", "api-key", "--json"]));
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    let numbers: Vec<u64> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["number"].as_u64().unwrap())
        .collect();
    assert_eq!(numbers, [3, 2, 1]);
}

#[test]
fn demo_get_text() {
    let env = Env::new();
    let out = stdout(env.cmd().args(["demo", "get", "db-password"]));
    assert!(String::from_utf8(out).unwrap().contains("demo"));
}

#[test]
fn demo_get_binary_is_byte_for_byte() {
    let env = Env::new();
    let out = stdout(env.cmd().args(["demo", "get", "tls-keystore"]));
    assert_eq!(&out[..4], [0xFE, 0xED, 0xFE, 0xED]);
}

#[test]
fn demo_get_disabled_version_fails() {
    let env = Env::new();
    let out = env
        .cmd()
        .args(["demo", "get", "api-key", "--version", "2"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).starts_with("error: "));
    assert!(out.stdout.is_empty());
}

#[test]
fn demo_set_json() {
    let env = Env::new();
    let out = stdout(
        env.cmd()
            .args(["demo", "set", "api-key", "--json"])
            .write_stdin("x\n"),
    );
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"disabled":[3],"failed":[],"list_error":null,"new_version":4})
    );
}

#[test]
fn demo_json_errors_go_to_stdout() {
    let env = Env::new();
    let out = env
        .cmd()
        .args(["demo", "versions", "nope", "--json"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["error"]["kind"], "not_found");
}

#[test]
fn demo_set_refuses_a_value_argument() {
    let env = Env::new();
    let out = env
        .cmd()
        .args(["demo", "set", "api-key", "hunter2"])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("takes no value argument"), "{err}");
    assert!(!err.contains("hunter2"));
}

#[test]
fn demo_ignores_account() {
    let env = Env::new();
    stdout(env.cmd().args(["--account", "whatever", "demo", "list"]));
}

#[test]
fn demo_without_a_tty_prints_help() {
    let env = Env::new();
    let out = String::from_utf8(stdout(env.cmd().arg("demo"))).unwrap();
    assert!(out.contains("Usage"), "{out}");
}

#[test]
fn help_still_lists_the_commands() {
    let env = Env::new();
    let out = String::from_utf8(stdout(env.cmd().arg("--help"))).unwrap();
    for c in ["list", "versions", "get", "set", "account", "demo"] {
        assert!(
            out.lines()
                .any(|l| l.trim_start().starts_with(&format!("{c} "))),
            "{c} missing from:\n{out}"
        );
    }
}
