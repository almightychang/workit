//! A sandbox is the server's child: its program, a person's shell or the
//! agent on a session, writes only to the Work's workspace, its screen is
//! the server's, and it is closed when the program ends or the server does.

mod fixture;

use std::time::{Duration, Instant};

use fixture::{active_work, start};
use tempfile::TempDir;
use workit_server::Workit;
use workit_server::status::Status;
use workit_core::{SandboxId, SessionId, workspace};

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
    workit.request(|state| workspace::open(state, sandbox.clone(), id.clone())).unwrap();

    let outside = dir.path().join("outside");
    let command = format!("touch inside {}; echo done-in-$WORKIT_SANDBOX\r", outside.display());
    workit.terminal(&sandbox).unwrap().input(command.into_bytes());
    let text = wait_for_screen(&workit, &sandbox, "done-in-x1");

    assert!(text.contains("done-in-x1"), "{text}");
    assert!(dir.path().join("home/workspaces").join(id.to_string()).join("inside").exists());
    assert!(!outside.exists());
}

#[test]
fn a_program_reports_its_status_and_has_its_question_answered() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let sandbox = SandboxId::from("x1");
    workit.request(|state| workspace::open(state, sandbox.clone(), id.clone())).unwrap();
    let terminal = workit.terminal(&sandbox).unwrap();

    terminal.input(b"printf '\\033]7501;state=blocked:kind=question\\007'\r".to_vec());
    let deadline = Instant::now() + PATIENCE;
    while terminal.status().unwrap().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(terminal.status().unwrap(), Some(Status::Blocked));

    let ask = "stty raw -echo; printf '\\033]7501;?\\007'; dd bs=1 count=11 2>/dev/null | od -An -c; stty sane\r";
    terminal.input(ask.as_bytes().to_vec());
    let answered = wait_for_screen(&workit, &sandbox, "?   :   s   t");
    assert!(answered.contains("?   :   s   t"), "{answered}");
}

#[test]
fn a_sandbox_closes_when_its_program_ends() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let sandbox = SandboxId::from("x1");
    workit.request(|state| workspace::open(state, sandbox.clone(), id.clone())).unwrap();

    workit.terminal(&sandbox).unwrap().input(b"exit\r".to_vec());

    assert_eq!(workit.close_exited(PATIENCE).unwrap(), Some(sandbox.clone()));
    assert!(workit.load().unwrap().sandboxes.is_empty());
    assert!(workit.terminal(&sandbox).is_none());
}

#[test]
fn a_restarted_server_finds_its_sandboxes_gone() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    workit.request(|state| workspace::open(state, "x1".into(), id.clone())).unwrap();
    drop(workit);

    let workit = start(&dir);

    let state = workit.load().unwrap();
    assert!(state.sandboxes.is_empty());
    assert!(state.workspaces.contains(&id));
}

#[test]
fn launching_starts_the_works_conversation_and_resumes_it_later() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let session = SessionId::new();
    workit.request(|state| workspace::launch(state, id.clone(), "x1".into(), session.clone())).unwrap();
    let command = format!("agent --session-id {session} --remote-control {id}");
    let started = wait_for_screen(&workit, &"x1".into(), &command);
    assert!(started.contains(&command), "{started}");

    workit.request(|state| workspace::stop(state, id.clone())).unwrap();
    workit.request(|state| workspace::launch(state, id.clone(), "x2".into(), SessionId::new())).unwrap();

    let resumed = wait_for_screen(&workit, &"x2".into(), &format!("agent --resume {session}"));
    assert!(resumed.contains(&format!("agent --resume {session}")), "{resumed}");
}

#[test]
fn a_restarted_server_resumes_the_agents_that_were_running() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let session = SessionId::new();
    workit.request(|state| workspace::launch(state, id.clone(), "x1".into(), session.clone())).unwrap();
    drop(workit);

    let workit = start(&dir);

    let sandbox = workit.load().unwrap().running.get(&id).cloned().expect("the agent runs again");
    let screen = wait_for_screen(&workit, &sandbox, &format!("agent --resume {session}"));
    assert!(screen.contains(&format!("agent --resume {session}")), "{screen}");
}
