//! A sandbox is the server's child: its program, a person's shell or the
//! agent on a session, writes only to the Work's workspace, its screen is
//! the server's, and it is closed when the program ends or the server does.

mod fixture;

use std::time::{Duration, Instant};

use fixture::{active_work, active_work_with, close_exited, start, start_at};
use tempfile::TempDir;
use workit_protocol::{Line, Mouse, MouseAction, MouseButton};
use workit_server::Workit;
use workit_server::claude::Claude;
use workit_server::status::Status;
use workit_core::{Agent, SandboxId, SessionId};
use workit_server::Action;

const PATIENCE: Duration = Duration::from_secs(10);

/// A folder outside /tmp, which sandboxes cover with a fresh one.
fn workdir() -> TempDir {
    tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap()
}

fn screen_text(workit: &Workit, sandbox: &SandboxId) -> String {
    let frame = workit.terminal(sandbox).unwrap().handle.frame().unwrap();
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
    workit.request(Action::OpenShell { sandbox: sandbox.clone(), work: id.clone() }).unwrap();

    let outside = dir.path().join("outside");
    let command = format!("touch inside {}; echo done-in-$WORKIT_SANDBOX\r", outside.display());
    workit.terminal(&sandbox).unwrap().handle.input(command.into_bytes());
    let text = wait_for_screen(&workit, &sandbox, "done-in-x1");

    assert!(text.contains("done-in-x1"), "{text}");
    assert!(dir.path().join("home/workspaces").join(id.to_string()).join("inside").exists());
    assert!(!outside.exists());
}

#[test]
fn a_sandbox_sees_the_hosts_gpus() {
    let gpus: Vec<&str> = ["/dev/nvidiactl", "/dev/kfd", "/dev/dri"].into_iter().filter(|device| std::path::Path::new(device).exists()).collect();
    if gpus.is_empty() {
        return eprintln!("this host has no GPU to see");
    }
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let sandbox = SandboxId::from("x1");
    workit.request(Action::OpenShell { sandbox: sandbox.clone(), work: id.clone() }).unwrap();

    let command = format!("ls -d {} && echo seen-$((40 + 2))\r", gpus.join(" "));
    workit.terminal(&sandbox).unwrap().handle.input(command.into_bytes());

    let text = wait_for_screen(&workit, &sandbox, "seen-42");
    assert!(text.contains("seen-42"), "{text}");
}

#[test]
fn a_program_reports_its_status_and_has_its_question_answered() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let sandbox = SandboxId::from("x1");
    workit.request(Action::OpenShell { sandbox: sandbox.clone(), work: id.clone() }).unwrap();
    let terminal = &workit.terminal(&sandbox).unwrap().handle;

    terminal.input(b"printf '\\033]7501;state=blocked:kind=question\\007'\r".to_vec());
    let deadline = Instant::now() + PATIENCE;
    while terminal.status().unwrap().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(terminal.status().unwrap().map(|report| report.status), Some(Status::Blocked));

    let ask = "stty raw -echo; printf '\\033]7501;?\\007'; dd bs=1 count=11 2>/dev/null | od -An -c; stty sane\r";
    terminal.input(ask.as_bytes().to_vec());
    let answered = wait_for_screen(&workit, &sandbox, "?   :   s   t");
    assert!(answered.contains("?   :   s   t"), "{answered}");
}

/// Polls until `done` holds or patience runs out.
fn eventually(mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + PATIENCE;
    loop {
        if done() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_screens_see_every_work_and_drive_its_sandboxes() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let line_of = |workit: &mut Workit| workit.overview().unwrap().works.into_iter().find(|line| line.id == id.to_string()).unwrap();
    let before = line_of(&mut workit);
    assert_eq!((before.agent, before.workspace.map(|workspace| workspace.sandboxes)), (None, Some(0)));

    let agent = workit.launch(Agent::Work(id.clone())).unwrap();
    workit.input(&agent, b"echo hi-$((40 + 2))\r".to_vec()).unwrap();
    let wide = |frame: &workit_protocol::Frame| frame.cols == 100 && frame.cells.iter().map(|cell| cell.text.as_str()).collect::<String>().contains("hi-42");
    assert!(eventually(|| wide(&workit.screen(&agent, 100, 30).unwrap())));
    workit.input(&agent, b"printf '\\033]7501;state=blocked\\007'\r".to_vec()).unwrap();
    let report = |line: Line| line.agent.and_then(|agent| agent.status);
    assert!(eventually(|| report(line_of(&mut workit)).is_some_and(|report| report.status == Status::Blocked)));
    assert!(!report(line_of(&mut workit)).unwrap().seen, "no one has looked since it asked");
    workit.screen(&agent, 100, 30).unwrap();
    assert!(report(line_of(&mut workit)).unwrap().seen, "showing its screen is looking at it");

    let line = line_of(&mut workit);
    assert_eq!(line.agent.unwrap().sandbox, agent.to_string());
    let workspace = line.workspace.unwrap();
    assert_eq!(workspace.sandboxes, 1);
    assert!(workspace.memory.is_some_and(|bytes| bytes > 0), "its shell holds memory");

    workit.stop(Agent::Work(id.clone())).unwrap();
    let stopped = line_of(&mut workit);
    assert_eq!((stopped.agent, stopped.conversation), (None, true), "a stopped agent's conversation stays to resume");
    assert_eq!(stopped.workspace.map(|workspace| workspace.sandboxes), Some(0));
}

#[test]
fn a_shell_runs_what_it_is_poked_and_release_ends_every_shell() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let shells = [workit.open_shell(id.clone()).unwrap(), workit.open_shell(id.clone()).unwrap()];
    let line = workit.overview().unwrap().works.into_iter().find(|line| line.id == id.to_string()).unwrap();
    let listed: std::collections::BTreeSet<String> = line.shells.into_iter().collect();
    assert_eq!(listed, shells.iter().map(ToString::to_string).collect());

    assert!(eventually(|| workit.poke(&shells[0], "touch poked").is_ok()), "bash takes pastes once its prompt is up");
    let poked = dir.path().join("home/workspaces").join(id.to_string()).join("poked");
    assert!(eventually(|| poked.exists()), "{}", screen_text(&workit, &shells[0]));

    workit.request(Action::Release(id.clone())).unwrap();
    assert!(shells.iter().all(|shell| workit.terminal(shell).is_none()), "the shells end with the workspace");
    assert!(workit.load().unwrap().shells.is_empty());
}

#[test]
fn a_sandbox_closes_when_its_program_ends() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let sandbox = SandboxId::from("x1");
    workit.request(Action::OpenShell { sandbox: sandbox.clone(), work: id.clone() }).unwrap();

    workit.terminal(&sandbox).unwrap().handle.input(b"exit\r".to_vec());

    assert_eq!(close_exited(&mut workit, PATIENCE), Some(sandbox.clone()));
    assert!(workit.load().unwrap().sandboxes().is_empty());
    assert!(workit.terminal(&sandbox).is_none());
}

#[test]
fn a_restarted_server_finds_its_sandboxes_gone() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    workit.request(Action::OpenShell { sandbox: "x1".into(), work: id.clone() }).unwrap();
    drop(workit);

    let workit = start(&dir);

    let state = workit.load().unwrap();
    assert!(state.sandboxes().is_empty());
    assert!(state.workspaces.contains(&id));
}

#[test]
fn launching_starts_the_works_conversation_and_resumes_it_later() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let session = SessionId::new();
    workit.request(Action::Launch { agent: Agent::Work(id.clone()), sandbox: "x1".into(), fresh: session.clone() }).unwrap();
    let command = format!("agent --session-id {session}");
    let started = wait_for_screen(&workit, &"x1".into(), "told: # workit: start");
    assert!(started.contains(&command), "{started}");
    assert!(started.contains(&format!("Your Work is {id}.")), "the agent is told which Work it is on: {started}");
    assert!(started.contains("told: # workit: start"), "a delegated Work's agent prepares to discuss it: {started}");
    assert_eq!(workit.load().unwrap().works[&id].status, workit_core::Status::Processing, "delegating starts the Work");

    workit.request(Action::Stop(Agent::Work(id.clone()))).unwrap();
    workit.request(Action::Launch { agent: Agent::Work(id.clone()), sandbox: "x2".into(), fresh: SessionId::new() }).unwrap();

    let resumed = wait_for_screen(&workit, &"x2".into(), &format!("agent --resume {session}"));
    assert!(resumed.contains(&format!("agent --resume {session}")), "{resumed}");
    assert!(!resumed.contains("told:"), "a resumed conversation goes on as it was: {resumed}");
}

#[test]
fn claude_code_trusts_the_project_and_resumes_only_a_conversation_it_saved() {
    let dir = workdir();
    let home = dir.path().join("claude-home");
    std::fs::create_dir(&home).unwrap();
    let (mut workit, id) = active_work_with(&dir, Some(Claude { home: home.clone() }));
    let session = SessionId::new();
    workit.request(Action::Launch { agent: Agent::Work(id.clone()), sandbox: "x1".into(), fresh: session.clone() }).unwrap();
    let config = std::fs::read_to_string(home.join(".claude.json")).unwrap();
    assert!(config.contains("hasTrustDialogAccepted"), "{config}");

    workit.request(Action::Stop(Agent::Work(id.clone()))).unwrap();
    workit.request(Action::Launch { agent: Agent::Work(id.clone()), sandbox: "x2".into(), fresh: SessionId::new() }).unwrap();
    let fresh = format!("agent --session-id {session}");
    assert!(wait_for_screen(&workit, &"x2".into(), &fresh).contains(&fresh), "nothing was said, so nothing to resume");

    let workspace: String = dir.path().join("home/workspaces").join(id.to_string()).to_str().unwrap().into();
    let folder: String = workspace.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    std::fs::create_dir_all(home.join(".claude/projects").join(&folder)).unwrap();
    std::fs::write(home.join(".claude/projects").join(&folder).join(format!("{session}.jsonl")), "").unwrap();
    workit.request(Action::Stop(Agent::Work(id.clone()))).unwrap();
    workit.request(Action::Launch { agent: Agent::Work(id.clone()), sandbox: "x3".into(), fresh: SessionId::new() }).unwrap();
    let resumed = format!("agent --resume {session}");
    assert!(wait_for_screen(&workit, &"x3".into(), &resumed).contains(&resumed));
}

#[test]
fn a_restarted_server_resumes_the_agents_that_were_running() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let session = SessionId::new();
    workit.request(Action::Launch { agent: Agent::Work(id.clone()), sandbox: "x1".into(), fresh: session.clone() }).unwrap();
    drop(workit);

    let workit = start(&dir);

    let sandbox = workit.load().unwrap().running.get(&Agent::Work(id.clone())).cloned().expect("the agent runs again");
    let screen = wait_for_screen(&workit, &sandbox, &format!("agent --resume {session}"));
    assert!(screen.contains(&format!("agent --resume {session}")), "{screen}");
}

#[test]
fn the_desk_works_in_its_own_folder_and_resumes_after_a_restart() {
    let dir = workdir();
    let mut workit = start(&dir);
    let sandbox = workit.launch(Agent::Desk).unwrap();
    let session = workit.load().unwrap().sessions.get(&Agent::Desk).cloned().expect("the Desk's conversation is recorded");
    let started = wait_for_screen(&workit, &sandbox, "told: # workit: welcome");
    assert!(started.contains(&format!("agent --session-id {session}")), "{started}");
    assert!(started.contains("told: # workit: welcome"), "with no project yet, the Desk greets the person: {started}");
    workit.input(&sandbox, b"touch desk-file ../outside\n".to_vec()).unwrap();
    let desk = dir.path().join("home/desk");
    assert!(eventually(|| desk.join("desk-file").exists()), "the Desk writes in its folder");
    assert!(!dir.path().join("home/outside").exists(), "and nowhere else in the home");
    drop(workit);

    let workit = start(&dir);

    let sandbox = workit.load().unwrap().running.get(&Agent::Desk).cloned().expect("the Desk runs again");
    let resumed = format!("agent --resume {session}");
    assert!(wait_for_screen(&workit, &sandbox, &resumed).contains(&resumed));
}

#[test]
fn claude_code_draws_fullscreen_even_once_it_gave_fullscreen_up_on_this_machine() {
    let dir = workdir();
    let mut workit = start(&dir);
    let sandbox = workit.launch(Agent::Desk).unwrap();
    wait_for_screen(&workit, &sandbox, "You are the Desk");
    workit.input(&sandbox, b"echo $CLAUDE_CODE_NO_FLICKER > flicker\n".to_vec()).unwrap();
    let flicker = dir.path().join("home/desk/flicker");
    assert!(eventually(|| std::fs::read_to_string(&flicker).is_ok_and(|text| text == "1\n")));
}

#[test]
fn the_desk_greets_no_one_once_there_is_a_project() {
    let dir = workdir();
    let (mut workit, _) = active_work(&dir);
    let sandbox = workit.launch(Agent::Desk).unwrap();
    let started = wait_for_screen(&workit, &sandbox, "You are the Desk");
    assert!(!started.contains("told:"), "{started}");
}

#[test]
fn a_sandbox_reaches_the_socket_its_server_makes_later_even_with_the_home_under_tmp() {
    let (dir, home) = (workdir(), tempfile::tempdir_in("/tmp").unwrap());
    let mut workit = start_at(&dir, home.path().to_owned(), None);
    let sandbox = workit.launch(Agent::Desk).unwrap();
    wait_for_screen(&workit, &sandbox, "You are the Desk");
    let socket = workit_protocol::socket(home.path());
    let _server = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    workit.input(&sandbox, format!("test -S {} && touch reached\n", socket.display()).into_bytes()).unwrap();
    assert!(eventually(|| home.path().join("desk/reached").exists()), "the socket is in sight inside the sandbox");
}

#[test]
fn the_mouse_reaches_a_program_only_once_it_asks_for_the_mouse() {
    let dir = workdir();
    let mut workit = start(&dir);
    let sandbox = workit.launch(Agent::Desk).unwrap();
    wait_for_screen(&workit, &sandbox, "You are the Desk");
    let click = Mouse { action: MouseAction::Press, button: Some(MouseButton::Left), col: 2, row: 3 };
    workit.mouse(&sandbox, click).unwrap();
    assert!(!workit.screen(&sandbox, 80, 24).unwrap().mouse, "a screen says the mouse is free for a person's selection");
    let asks_and_reads = "stty raw -echo; printf '\\033[?1000h\\033[?1006h'; dd bs=1 count=9 of=heard 2>/dev/null\n";
    workit.input(&sandbox, asks_and_reads.as_bytes().to_vec()).unwrap();

    let heard = dir.path().join("home/desk/heard");
    let read = || std::fs::read(&heard).unwrap_or_default();
    assert!(eventually(|| workit.mouse(&sandbox, click).is_ok() && read().len() == 9), "{}", screen_text(&workit, &sandbox));
    assert_eq!(read(), b"\x1b[<0;3;4M", "a left press at the third column of the fourth row, in SGR");
    assert!(workit.screen(&sandbox, 80, 24).unwrap().mouse, "and then that the program reads it");
}

/// Every process the one at `root` started, and theirs, in the order /proc lists them.
fn descendants(root: u32) -> Vec<u32> {
    let children = |pid: u32| std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).unwrap_or_default();
    let mut found = vec![root];
    let mut at = 0;
    while let Some(&pid) = found.get(at) {
        found.extend(children(pid).split_whitespace().filter_map(|child| child.parse::<u32>().ok()));
        at += 1;
    }
    found.split_off(1)
}

#[test]
fn a_process_is_known_by_the_sandbox_it_runs_in_however_deep() {
    let dir = workdir();
    let mut workit = start(&dir);
    let sandbox = workit.launch(Agent::Desk).unwrap();
    wait_for_screen(&workit, &sandbox, "You are the Desk");
    workit.input(&sandbox, b"sh -c 'sleep 30'\n".to_vec()).unwrap();
    let program = workit.terminal(&sandbox).unwrap().pid.unwrap();
    let deepest = || descendants(program).last().copied();
    assert!(eventually(|| descendants(program).len() >= 3), "the sleep runs under the Desk's shell");

    assert_eq!(workit.sandbox_of(deepest().unwrap()), Some(sandbox));
    assert_eq!(workit.sandbox_of(std::process::id()), None, "this test runs in no sandbox");
}

#[test]
fn a_poke_is_pasted_whole_and_sent_only_to_a_program_that_takes_pastes() {
    let dir = workdir();
    let mut workit = start(&dir);
    let sandbox = workit.launch(Agent::Desk).unwrap();
    wait_for_screen(&workit, &sandbox, "You are the Desk");
    assert!(workit.poke(&sandbox, "echo typed").is_err(), "a program that never turned on bracketed paste takes no poke");

    let takes_pastes = "stty raw -echo; printf '\\033[?2004h'; dd bs=1 count=22 of=heard 2>/dev/null\n";
    workit.input(&sandbox, takes_pastes.as_bytes().to_vec()).unwrap();
    let heard = dir.path().join("home/desk/heard");
    let read = || std::fs::read(&heard).unwrap_or_default();
    assert!(eventually(|| workit.poke(&sandbox, "a\n\x1b[201~b").is_ok()), "{}", screen_text(&workit, &sandbox));
    assert!(eventually(|| read().len() == 22));
    assert_eq!(read(), b"\x1b[200~a\n [201~b\x1b[201~\r", "one paste, its escape blanked so it cannot end the paste early, then Enter");
}
