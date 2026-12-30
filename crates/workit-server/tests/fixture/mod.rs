//! A remote to clone from, a server whose agent only says how it was run,
//! and a Work with a workspace on it.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use jiff::civil::date;
use workit_server::{Action, Ended, Event, Workit};
use workit_core::{Agent, Project, ProjectId, SandboxId, Work, WorkId, Workspace};
use workit_agent::Accounts;
use workit_server::store::Text;
use workit_server::sandbox::Programs;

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

/// Adds a project of a repository in `dir`.
pub fn project(dir: &TempDir, workit: &mut Workit) -> ProjectId {
    let id = ProjectId::new();
    let repo = Project { name: "repo".parse().unwrap(), url: remote(dir).as_str().into() };
    workit.request(Action::AddProject { id: id.clone(), project: repo }).unwrap();
    id
}

pub fn text(body: &str) -> Text {
    Text { title: "title".into(), created: date(2026, 12, 1), body: body.into() }
}

/// Starts the server in `dir`, or starts it again.
pub fn start(dir: &TempDir) -> Workit {
    start_at(dir, dir.path().join("home"))
}

/// Starts the server on `home`; the person's own home, and a stand-in for
/// Claude Code, are kept in `dir`. The stand-in says how it was run, saves
/// its conversation as Claude Code does, and becomes a shell. It is written
/// once: a server started again runs the same file, which a process still
/// forking from the last server could hold open for writing.
pub fn start_at(dir: &TempDir, home: PathBuf) -> Workit {
    let claude = dir.path().join("claude");
    if !claude.exists() {
        std::fs::write(&claude, include_str!("claude.sh")).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let user_home = user_home(dir);
    std::fs::create_dir_all(user_home.join(".claude")).unwrap();
    let accounts = Accounts { user_home, folder: home.join("accounts"), programs: dir.path().into() };
    let programs = Programs { shell: vec!["bash".into(), "--norc".into(), "--noprofile".into()], accounts };
    Workit::start(home, programs).unwrap()
}

/// The home of the person whose server it is.
pub fn user_home(dir: &TempDir) -> PathBuf {
    dir.path().join("user_home")
}

/// A server with one project and one Active Work in it, the shell that
/// made its workspace already ended.
pub fn active_work(dir: &TempDir) -> (Workit, WorkId) {
    let mut workit = start(dir);
    let id = WorkId::new();
    let work = Work::new(project(dir, &mut workit));
    workit.request(Action::CreateWork { id: id.clone(), work, text: text("") }).unwrap();
    workit.request(Action::OpenShell { sandbox: "x0".into(), work: id.clone() }).unwrap();
    workit.request(Action::SandboxExited("x0".into())).unwrap();
    assert_eq!(close_exited(&mut workit, Duration::from_secs(10)), Some("x0".into()), "the first shell ends");
    (workit, id)
}

/// Runs the event loop for up to `patience` until a sandbox's program ends,
/// closes it, and names it. No client asks in a test.
pub fn close_exited(workit: &mut Workit, patience: Duration) -> Option<SandboxId> {
    until_ended(workit, patience, |ended| match ended {
        Ended::Program(exit) => Some(exit.sandbox.clone()),
        _ => None,
    })
}

/// Handles events as the event loop thread would, until `wanted` picks one
/// out, or `patience` runs out.
pub fn until_ended<T>(workit: &mut Workit, patience: Duration, wanted: impl Fn(&Ended) -> Option<T>) -> Option<T> {
    let deadline = Instant::now() + patience;
    loop {
        let ended = match workit.next(Some(deadline.saturating_duration_since(Instant::now())))? {
            Event::Ended(ended) => ended,
            Event::TurnEnded(sandbox) => {
                workit.turn_ended(sandbox).unwrap();
                continue;
            }
            Event::Seen(sandbox) => {
                workit.attend(&sandbox).unwrap();
                continue;
            }
            Event::Asked { .. } => unreachable!("no client asks in a test"),
        };
        let found = wanted(&ended);
        workit.handle(ended).unwrap();
        if found.is_some() {
            return found;
        }
    }
}

/// The workspace's agent, once begun.
pub fn agent_in(workit: &Workit, workspace: &Workspace) -> Option<Agent> {
    workit.load().unwrap().agent_in(workspace).map(|(_, agent)| agent.clone())
}
