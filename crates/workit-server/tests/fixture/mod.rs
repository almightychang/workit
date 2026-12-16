//! A remote to clone from, a server whose agent only says how it was run,
//! and a Work with a workspace on it.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use tempfile::TempDir;
use jiff::civil::date;
use workit_server::{Action, Ended, Event, Workit};
use workit_core::{Project, ProjectId, SandboxId, Work, WorkId};
use workit_server::claude::Claude;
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

/// Starts the server in `dir`, or starts it again.
pub fn text(body: &str) -> Text {
    Text { title: "title".into(), created: date(2026, 12, 1), body: body.into() }
}

pub fn start(dir: &TempDir) -> Workit {
    start_with(dir, None)
}

/// Starts the server, its agent standing in for Claude Code with this home.
pub fn start_with(dir: &TempDir, claude: Option<Claude>) -> Workit {
    start_at(dir, dir.path().join("home"), claude)
}

/// Starts the server on `home`, its agent kept in `dir`. The agent is
/// written once: a server started again runs the same file, which a process
/// still forking from the last server could hold open for writing.
pub fn start_at(dir: &TempDir, home: PathBuf, claude: Option<Claude>) -> Workit {
    let agent = dir.path().join("agent");
    if !agent.exists() {
        let script = "#!/bin/sh\necho \"agent $1 $2\"\nprintf '%s\\n' \"$4\" | grep -E 'Your Work is|You are the Desk'\n[ -n \"$5\" ] && printf 'told: %s\\n' \"$(printf '%s' \"$5\" | tr -s '\\n' ' ')\"\nexec sh\n";
        std::fs::write(&agent, script).unwrap();
        std::fs::set_permissions(&agent, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let programs = Programs { shell: vec!["bash".into(), "--norc".into(), "--noprofile".into()], agent: vec![agent.to_str().unwrap().into()], claude };
    Workit::start(home, programs).unwrap()
}

/// A server with one project and one Active Work in it, the shell that
/// made its workspace already ended.
pub fn active_work(dir: &TempDir) -> (Workit, WorkId) {
    active_work_with(dir, None)
}

pub fn active_work_with(dir: &TempDir, claude: Option<Claude>) -> (Workit, WorkId) {
    let mut workit = start_with(dir, claude);
    let id = WorkId::new();
    let work = Work::new(project(dir, &mut workit));
    workit.request(Action::CreateWork { id: id.clone(), work, text: text("") }).unwrap();
    workit.request(Action::OpenShell { sandbox: "x0".into(), work: id.clone() }).unwrap();
    workit.request(Action::Close("x0".into())).unwrap();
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
            Event::Reported { sandbox, status } => {
                workit.reported(sandbox, status).unwrap();
                continue;
            }
            Event::Seen(sandbox) => {
                workit.seen(&sandbox).unwrap();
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
