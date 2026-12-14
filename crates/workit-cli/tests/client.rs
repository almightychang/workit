//! The client starts the server when none answers, except inside a sandbox.

use std::process::Command;

#[test]
fn a_client_in_a_sandbox_never_starts_a_server() {
    let home = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_workit"))
        .arg("list")
        .env("WORKIT_HOME", home.path())
        .env("WORKIT_SANDBOX", "x1")
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("the server runs outside the sandbox"));
    assert!(!home.path().join("server.lock").exists());
}
