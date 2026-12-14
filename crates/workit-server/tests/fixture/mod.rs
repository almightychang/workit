//! A remote to clone from, and a Work with a workspace on it.

use std::path::Path;
use std::process::Command;

use tempfile::TempDir;
use workit_server::Workit;
use workit_server::domain::{Ticket, WorkId};

pub fn git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(cwd)
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

pub fn remote(dir: &TempDir) -> String {
    let remote = dir.path().join("remote");
    std::fs::create_dir(&remote).unwrap();
    git(&remote, &["init", "--quiet"]);
    git(&remote, &["commit", "--quiet", "--allow-empty", "-m", "start"]);
    remote.to_str().unwrap().to_owned()
}

/// A server with one project and one Active Work in it.
pub fn active_work(dir: &TempDir) -> (Workit, WorkId) {
    let url = remote(dir);
    let mut workit = Workit::start(dir.path().join("home"), 2, vec!["sh".into()]).unwrap();
    workit.request(|server| server.add_project("owner/repo".parse().unwrap(), url.as_str().into())).unwrap();
    let id = WorkId::new();
    let ticket = Ticket::new(Some("owner/repo".parse().unwrap()), "title".into(), jiff::civil::date(2026, 12, 14));
    workit.request(|server| server.create_work(id, ticket)).unwrap();
    workit.request(|server| server.create_workspace(id)).unwrap();
    (workit, id)
}
