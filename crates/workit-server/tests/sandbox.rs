//! A sandbox is the server's child: its program, a person's shell or the
//! agent on a session, writes only to the Work's workspace, its screen is
//! the server's, and it is closed when the program ends or the server does.

mod fixture;

use std::time::{Duration, Instant};

use fixture::{active_work, start};
use tempfile::TempDir;
use workit_server::Workit;
use workit_server::domain::{Launch, SandboxId, SessionId};

const PATIENCE: Duration = Duration::from_secs(10);

/// A folder outside /tmp, which sandboxes cover with a fresh one.
fn workdir() -> TempDir {
    tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap()
}

fn screen_text(workit: &Workit, sandbox: &SandboxId) -> String {
    let frame = workit.terminal(sandbox).unwrap().frame().unwrap();
    let rows = frame.cells.chunks(usize::from(frame.cols));
    rows.map(|row| row.iter().map(|cell| cell.text.as_str()).collect::<String>()).collect::<Vec<_>>().join("\n")
}

fn wait_for_screen(workit: &Workit, sandbox: &SandboxId, wanted: &str) -> String {
    let deadline = Instant::now() + PATIENCE;
    loop {
        let text = screen_text(workit, sandbox);
        if text.contains(wanted) || Instant::now() > deadline {
            return text;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_sandbox_writes_only_to_its_workspace() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let sandbox = SandboxId::from("x1");
    workit.request(|server| server.open_sandbox(sandbox.clone(), id)).unwrap();

    let outside = dir.path().join("outside");
    let command = format!("touch inside {}; echo done-in-$WORKIT_SANDBOX\r", outside.display());
    workit.terminal(&sandbox).unwrap().input(command.into_bytes());
    let text = wait_for_screen(&workit, &sandbox, "done-in-x1");

    assert!(text.contains("done-in-x1"), "{text}");
    assert!(dir.path().join("home/workspaces").join(id.to_string()).join("inside").exists());
    assert!(!outside.exists());
}

#[test]
fn a_sandbox_closes_when_its_program_ends() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let sandbox = SandboxId::from("x1");
    workit.request(|server| server.open_sandbox(sandbox.clone(), id)).unwrap();

    workit.terminal(&sandbox).unwrap().input(b"exit\r".to_vec());

    assert_eq!(workit.close_exited(PATIENCE).unwrap(), Some(sandbox.clone()));
    assert!(workit.load().unwrap().host().sandboxes.is_empty());
    assert!(workit.terminal(&sandbox).is_none());
}

#[test]
fn a_restarted_server_finds_its_sandboxes_gone() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    workit.request(|server| server.open_sandbox("x1".into(), id)).unwrap();
    drop(workit);

    let workit = start(&dir);

    let host = workit.load().unwrap().host().clone();
    assert!(host.sandboxes.is_empty());
    assert!(host.workspaces.contains(&id));
}

#[test]
fn launching_starts_the_agent_on_a_new_session_and_resumes_it_later() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let session = SessionId::new();
    workit.request(|server| server.launch(id, "x1".into(), Launch::Start(session.clone()))).unwrap();
    let started = wait_for_screen(&workit, &"x1".into(), &format!("agent --session-id {session}"));
    assert!(started.contains(&format!("agent --session-id {session}")), "{started}");

    workit.request(|server| server.stop(&session)).unwrap();
    workit.request(|server| server.launch(id, "x2".into(), Launch::Resume(session.clone()))).unwrap();

    let resumed = wait_for_screen(&workit, &"x2".into(), &format!("agent --resume {session}"));
    assert!(resumed.contains(&format!("agent --resume {session}")), "{resumed}");
}

#[test]
fn a_restarted_server_resumes_the_sessions_that_were_running() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let session = SessionId::new();
    workit.request(|server| server.launch(id, "x1".into(), Launch::Start(session.clone()))).unwrap();
    drop(workit);

    let workit = start(&dir);

    let sandbox = workit.load().unwrap().host().running.get(&session).cloned().expect("the session runs again");
    let screen = wait_for_screen(&workit, &sandbox, &format!("agent --resume {session}"));
    assert!(screen.contains(&format!("agent --resume {session}")), "{screen}");
}
