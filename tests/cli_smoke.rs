#[test]
fn version_prints_crate_version() {
    assert_cmd::Command::cargo_bin("gsecret")
        .unwrap()
        .arg("--version")
        .assert()
        .success()
        .stdout(format!("gsecret {}\n", env!("CARGO_PKG_VERSION")));
}
