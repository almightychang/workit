//! A Work's workspace is a worktree of its project's clone: it starts from
//! the remote, its folder is collected once it is released, its branch
//! outlives it, and launching again resumes from that branch.

mod fixture;

use fixture::{active_work, git, start};
use workit_core::{Actor, Project, ProjectId, Status, WorkId};
use workit_server::{Action, Error, Workit};

fn finish(workit: &mut Workit, id: &WorkId, status: Status) {
    let mut work = workit.load().unwrap().works[id].clone();
    work.status = status;
    let (_, text) = workit.text(id).unwrap();
    workit.request(Action::Apply { actor: Actor::Outside, id: id.clone(), work, text }).unwrap();
}

#[test]
fn released_work_keeps_its_branch_and_resumes_from_it() {
    let dir = tempfile::tempdir().unwrap();
    let (mut workit, id) = active_work(&dir);
    let workspace = dir.path().join("home/workspaces").join(id.to_string());
    assert_eq!(git(&workspace, &["branch", "--show-current"]), format!("workit/{id}"));

    git(&workspace, &["commit", "--quiet", "--allow-empty", "-m", "work"]);
    std::fs::write(workspace.join("uncommitted"), "").unwrap();
    finish(&mut workit, &id, Status::Done);
    assert!(workit.load().unwrap().workspaces.is_empty());

    finish(&mut workit, &id, Status::InProgress);
    workit.request(Action::OpenShell { sandbox: "x1".into(), work: id.clone() }).unwrap();
    assert_eq!(git(&workspace, &["log", "-1", "--format=%s"]), "work");
    assert!(!workspace.join("uncommitted").exists(), "the released folder was collected before it was made again");
}

#[test]
fn a_clone_the_database_never_recorded_is_collected() {
    let dir = tempfile::tempdir().unwrap();
    let (workit, _) = active_work(&dir);
    let crashed = dir.path().join("home/projects").join(ProjectId::new().to_string());
    std::fs::create_dir_all(crashed.join(".git")).unwrap();
    drop(workit);

    let workit = start(&dir);

    assert!(!crashed.exists(), "a clone made before a crash, never committed, is garbage");
    let known = workit.load().unwrap().projects.keys().map(|project| dir.path().join("home/projects").join(project.to_string())).collect::<Vec<_>>();
    assert!(known.iter().all(|clone| clone.exists()));
}

#[test]
fn a_failed_clone_adds_no_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut workit = start(&dir);
    let missing = dir.path().join("missing");
    let repo = Project { name: "repo".parse().unwrap(), url: missing.to_str().unwrap().into() };
    let outcome = workit.request(Action::AddProject { id: ProjectId::new(), project: repo });
    assert!(matches!(outcome, Err(Error::Git { .. })), "{outcome:?}");
    assert!(workit.load().unwrap().projects.is_empty());
}

#[test]
fn uncommitted_changes_refuse_the_release_until_committed() {
    let dir = tempfile::tempdir().unwrap();
    let (mut workit, id) = active_work(&dir);
    let workspace = dir.path().join("home/workspaces").join(id.to_string());
    std::fs::write(workspace.join("notes"), "draft").unwrap();
    assert!(matches!(workit.release(id.clone(), false), Err(Error::Refused(_))));

    git(&workspace, &["add", "notes"]);
    git(&workspace, &["commit", "--quiet", "-m", "notes"]);
    workit.release(id.clone(), false).unwrap();
    assert!(!workit.load().unwrap().workspaces.contains(&id));
}
