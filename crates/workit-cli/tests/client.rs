//! The client starts the server when none answers, except inside a sandbox,
//! and `server stop` ends it; a client of another build is refused.

use std::io::Write;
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
fn help_and_the_tutorial_need_no_server() {
    let data = tempfile::tempdir().unwrap();
    for args in [&["--help"][..], &["edit", "--help"], &["tutorial"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_workit")).args(args).env("XDG_DATA_HOME", data.path()).output().unwrap();
        assert!(output.status.success() && !output.stdout.is_empty(), "{args:?}: {output:?}");
    }
    assert!(!data.path().join("workit").exists());
}

/// Whether the process has ended: gone, or a zombie its parent, outside
/// workit, has not reaped yet.
fn ended(pid: &str) -> bool {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    stat.rsplit_once(") ").is_none_or(|(_, after)| after.starts_with(['Z', 'X']))
}

#[test]
fn server_stop_ends_the_server_the_client_started() {
    let data = tempfile::tempdir().unwrap();
    let workit = |args: &[&str]| Command::new(env!("CARGO_BIN_EXE_workit")).args(args).env("XDG_DATA_HOME", data.path()).output().unwrap();
    assert!(workit(&["list"]).status.success());
    let pid = std::fs::read_to_string(data.path().join("workit/server.lock")).unwrap();
    assert!(!ended(&pid));

    assert_eq!(String::from_utf8_lossy(&workit(&["server", "stop"]).stdout), "the server stopped\n");
    assert!(ended(&pid));
    assert_eq!(String::from_utf8_lossy(&workit(&["server", "stop"]).stdout), "no server runs\n");
}

#[test]
fn a_server_that_cannot_start_says_why_to_the_client() {
    let data = tempfile::tempdir().unwrap();
    std::fs::create_dir(data.path().join("workit")).unwrap();
    std::fs::write(data.path().join("workit/workit.db"), "not a database, but long enough to be read as one's header").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_workit")).arg("list").env("XDG_DATA_HOME", data.path()).output().unwrap();

    assert!(!output.status.success());
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(said.contains("the server did not start: "), "{said}");
    assert!(said.contains("workit.db"), "the client names what kept the server from starting: {said}");
}

#[test]
fn a_client_of_another_build_is_refused_until_the_server_restarts() {
    let data = tempfile::tempdir().unwrap();
    let other = data.path().join("other-build");
    std::fs::copy(env!("CARGO_BIN_EXE_workit"), &other).unwrap();
    std::fs::OpenOptions::new().append(true).open(&other).unwrap().write_all(b"another build").unwrap();
    let run = |binary: &std::path::Path, args: &[&str]| Command::new(binary).args(args).env("XDG_DATA_HOME", data.path()).output().unwrap();
    let this = std::path::Path::new(env!("CARGO_BIN_EXE_workit"));
    assert!(run(this, &["list"]).status.success());

    let refused = run(&other, &["list"]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("another build"), "{refused:?}");

    run(this, &["server", "stop"]);
    assert!(run(&other, &["list"]).status.success());
    run(&other, &["server", "stop"]);
}
