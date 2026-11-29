//! `vitrify --version` names the binary and the workspace version.

use assert_cmd::Command;

#[test]
fn version_names_the_binary_and_its_version() {
    Command::cargo_bin("vitrify")
        .unwrap()
        .arg("--version")
        .assert()
        .success()
        .stdout(format!("vitrify {}\n", env!("CARGO_PKG_VERSION")));
}
