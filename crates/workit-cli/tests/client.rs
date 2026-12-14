//! The client starts the server when none answers, except inside a sandbox,
//! and `server stop` ends it.

use std::process::Command;

#[test]
fn a_client_in_a_sandbox_never_starts_a_server() {
    let data = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_workit"))
        .arg("list")
        .env("XDG_DATA_HOME", data.path())
        .env("WORKIT_SANDBOX", "x1")
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("the server runs outside the sandbox"));
    assert!(!data.path().join("workit").exists());
}

#[test]
fn server_stop_ends_the_server_the_client_started() {
    let data = tempfile::tempdir().unwrap();
    let workit = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_workit")).args(args).env("XDG_DATA_HOME", data.path()).output().unwrap();
    assert!(workit(&["list"]).status.success());
    let pid = std::fs::read_to_string(data.path().join("workit/server.lock")).unwrap();
    assert!(std::path::Path::new(&format!("/proc/{pid}")).exists());

    assert_eq!(String::from_utf8_lossy(&workit(&["server", "stop"]).stdout), "the server stopped\n");
    assert!(!std::path::Path::new(&format!("/proc/{pid}")).exists());
    assert_eq!(String::from_utf8_lossy(&workit(&["server", "stop"]).stdout), "no server runs\n");
}
