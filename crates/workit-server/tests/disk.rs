//! A Work's workspace is a worktree of its project's clone: it starts from
//! the remote, its folder is collected once it is released, its branch
//! outlives it, and launching again resumes from that branch.

use std::path::Path;
use std::process::Command;

use tempfile::TempDir;
use workit_server::domain::{Actor, Status, Ticket, WorkId};
use workit_server::{Error, Workit};

fn git(cwd: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(cwd)
        .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"])
        .args(args)
        .output()
        .expect("git runs");
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn remote(dir: &TempDir) -> String {
    let remote = dir.path().join("remote");
    std::fs::create_dir(&remote).unwrap();
    git(&remote, &["init", "--quiet"]);
    git(&remote, &["commit", "--quiet", "--allow-empty", "-m", "start"]);
    remote.to_str().unwrap().to_owned()
}

fn finish(workit: &mut Workit, id: WorkId, status: Status) {
    let mut ticket = workit.load().unwrap().db().works.ticket(id).unwrap().clone();
    ticket.status = status;
    workit.request(|server| server.apply(&Actor::Outside, id, ticket)).unwrap();
}

#[test]
fn released_work_keeps_its_branch_and_resumes_from_it() {
    let dir = tempfile::tempdir().unwrap();
    let url = remote(&dir);
    let home = dir.path().join("home");
    let mut workit = Workit::open(home.clone(), 2).unwrap();
    let project = "owner/repo".parse().unwrap();
    workit.request(|server| server.add_project(project, url.as_str().into())).unwrap();

    let id = WorkId::new();
    let ticket = Ticket::new(Some("owner/repo".parse().unwrap()), "title".into(), jiff::civil::date(2026, 12, 13));
    workit.request(|server| server.create_work(id, ticket)).unwrap();
    workit.request(|server| server.create_workspace(id)).unwrap();
    let workspace = home.join("workspaces").join(id.to_string());
    assert_eq!(git(&workspace, &["branch", "--show-current"]), format!("workit/{id}"));

    git(&workspace, &["commit", "--quiet", "--allow-empty", "-m", "work"]);
    assert!(workit.collect_garbage().unwrap().is_empty());
    assert!(workspace.exists());
    finish(&mut workit, id, Status::Done);
    assert!(workit.load().unwrap().host().workspaces.is_empty());
    assert!(workit.collect_garbage().unwrap().is_empty());
    assert!(!workspace.exists());

    finish(&mut workit, id, Status::InProgress);
    workit.request(|server| server.create_workspace(id)).unwrap();
    assert_eq!(git(&workspace, &["log", "-1", "--format=%s"]), "work");
}

#[test]
fn a_failed_clone_adds_no_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = Workit::open(dir.path().join("home"), 2).unwrap();
    let missing = dir.path().join("missing");
    let project = "owner/repo".parse().unwrap();
    let outcome = workit.request(|server| server.add_project(project, missing.to_str().unwrap().into()));
    assert!(matches!(outcome, Err(Error::Git { .. })), "{outcome:?}");
    assert!(workit.load().unwrap().db().projects.is_empty());
}
