mod fixture;

use std::time::{Duration, Instant};

use fixture::{active_work, agent_in, close_exited, start, start_at, user_home};
use tempfile::TempDir;
use workit_protocol::{Event, ImageKind, Input, Key, KeyCode, KeyModifiers, Line, Mouse, MouseAction, MouseButton, View};
use workit_server::{Ended, Workit};
use workit_server::status::Status;
use workit_agent::{AccountStore, Harness};
use workit_core::{AccountName, Fresh, SandboxId, SessionId, WorkId, desk};
use workit_server::Action;

const PATIENCE: Duration = Duration::from_secs(10);

fn launch_as(workit: &mut Workit, work: WorkId, sandbox: SandboxId, session: SessionId) {
    let fresh = Fresh { sandbox, session, account: "claude".parse().unwrap() };
    workit.request(Action::Launch { work, account: None, fresh }).unwrap();
}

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
    let line_of = |workit: &mut Workit| workit.overview().unwrap().works.into_iter().find(|line| line.id == id).unwrap();
    let before = line_of(&mut workit);
    assert_eq!((before.agent, before.workspace.map(|workspace| workspace.sandboxes)), (None, Some(0)));

    let agent = workit.launch(id.clone(), None).unwrap();
    workit.input(&agent, b"echo hi-$((40 + 2))\r".to_vec()).unwrap();
    let wide = |frame: &workit_protocol::Frame| frame.cols == 100 && frame.cells.iter().map(|cell| cell.text.as_str()).collect::<String>().contains("hi-42");
    assert!(eventually(|| wide(&workit.screen(&agent, 100, 30, None).unwrap().frame)));
    workit.input(&agent, b"printf '\\033]7501;state=blocked\\007'\r".to_vec()).unwrap();
    let report = |line: Line| line.agent.and_then(|agent| agent.status);
    assert!(eventually(|| report(line_of(&mut workit)).is_some_and(|report| report.status == Status::Blocked)));
    assert!(!report(line_of(&mut workit)).unwrap().seen, "no one has looked since it asked");
    workit.screen(&agent, 100, 30, None).unwrap();
    assert!(report(line_of(&mut workit)).unwrap().seen, "showing its screen is looking at it");

    let line = line_of(&mut workit);
    assert_eq!(line.agent.unwrap().sandbox, agent);
    let workspace = line.workspace.unwrap();
    assert_eq!(workspace.sandboxes, 1);
    assert!(workspace.memory.is_some_and(|bytes| bytes > 0), "its shell holds memory");

    workit.stop(id.clone()).unwrap();
    let stopped = line_of(&mut workit);
    assert_eq!((stopped.agent, stopped.conversation), (None, true), "a stopped agent's conversation stays to resume");
    assert_eq!(stopped.workspace.map(|workspace| workspace.sandboxes), Some(0));
}

#[test]
fn a_shell_runs_what_it_is_poked_and_release_ends_every_shell() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let shells = [workit.open_shell(id.clone()).unwrap(), workit.open_shell(id.clone()).unwrap()];
    let line = workit.overview().unwrap().works.into_iter().find(|line| line.id == id).unwrap();
    let listed: std::collections::BTreeSet<SandboxId> = line.shells.into_iter().collect();
    assert_eq!(listed, shells.iter().cloned().collect());

    assert!(eventually(|| workit.poke(&shells[0], "touch poked").is_ok()), "bash takes pastes once its prompt is up");
    let poked = dir.path().join("home/workspaces").join(id.to_string()).join("poked");
    assert!(eventually(|| poked.exists()), "{}", screen_text(&workit, &shells[0]));

    workit.request(Action::Release(id.clone())).unwrap();
    assert!(shells.iter().all(|shell| workit.terminal(shell).is_none()), "the shells end with the workspace");
    assert!(workit.load().unwrap().shells_in(&id.workspace()).next().is_none());
}

#[test]
fn a_sandbox_closes_when_its_program_ends() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let sandbox = SandboxId::from("x1");
    workit.request(Action::OpenShell { sandbox: sandbox.clone(), work: id.clone() }).unwrap();

    workit.terminal(&sandbox).unwrap().handle.input(b"exit\r".to_vec());

    assert_eq!(close_exited(&mut workit, PATIENCE), Some(sandbox.clone()));
    assert!(workit.load().unwrap().sandboxes.is_empty());
    assert!(workit.terminal(&sandbox).is_none());
}

#[test]
fn what_an_agents_last_run_did_is_not_taken_for_its_next_runs() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    for (command, is_last) in [
        ("printf '\\033]7501;state=working\\007\\033]7501;state=done\\007'\r", (|ended| matches!(ended, Ended::Turn(_))) as fn(&Ended) -> bool),
        ("exit\r", |ended| matches!(ended, Ended::Program(_))),
    ] {
        let sandbox = workit.launch(id.clone(), None).unwrap();
        workit.input(&sandbox, command.into()).unwrap();
        let ended = loop {
            match workit.next(Some(PATIENCE)).expect("the program is heard") {
                workit_server::Event::Ended(ended) if is_last(&ended) => break ended,
                _ => {}
            }
        };
        workit.stop(id.clone()).unwrap();
        assert_eq!(workit.launch(id.clone(), None).unwrap(), sandbox, "the next run is in the same sandbox");

        workit.handle(ended).unwrap();
        let state = workit.load().unwrap();
        assert!(state.is_running(&id) && state.inbox.is_empty(), "{command:?}");
        workit.stop(id.clone()).unwrap();
    }
}

#[test]
fn a_restarted_server_finds_its_sandboxes_gone() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    workit.request(Action::OpenShell { sandbox: "x1".into(), work: id.clone() }).unwrap();
    drop(workit);

    let workit = start(&dir);

    let state = workit.load().unwrap();
    assert!(state.sandboxes.is_empty());
    assert!(state.is_active(&id));
}

#[test]
fn launching_starts_the_works_conversation_and_resumes_it_later() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let session = SessionId::new();
    launch_as(&mut workit, id.clone(), "x1".into(), session.clone());
    let command = format!("agent --session-id {session}");
    let started = wait_for_screen(&workit, &"x1".into(), "told: # workit: start");
    assert!(started.contains(&command), "{started}");
    assert!(started.contains(&format!("Your Work is {id}.")), "the agent is told which Work it is on: {started}");
    assert!(started.contains("told: # workit: start"), "a delegated Work's agent prepares to discuss it: {started}");
    assert_eq!(workit.load().unwrap().works[&id].status, workit_core::Status::Processing, "delegating starts the Work");

    workit.stop(id.clone()).unwrap();
    launch_as(&mut workit, id.clone(), "x2".into(), SessionId::new());

    let resumed = wait_for_screen(&workit, &"x1".into(), &format!("agent --resume {session}"));
    assert!(resumed.contains(&format!("agent --resume {session}")), "{resumed}");
    assert!(!resumed.contains("told:"), "a resumed conversation goes on as it was: {resumed}");
}

#[test]
fn claude_code_trusts_the_project_and_starts_over_a_conversation_it_never_saved() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let session = SessionId::new();
    launch_as(&mut workit, id.clone(), "x1".into(), session.clone());
    let config = std::fs::read_to_string(user_home(&dir).join(".claude.json")).unwrap();
    assert!(config.contains("hasTrustDialogAccepted"), "{config}");
    let fresh = format!("agent --session-id {session}");
    assert!(wait_for_screen(&workit, &"x1".into(), "told:").contains(&fresh));

    workit.stop(id.clone()).unwrap();
    std::fs::remove_dir_all(user_home(&dir).join(".claude/projects")).unwrap();
    launch_as(&mut workit, id.clone(), "x2".into(), SessionId::new());

    assert!(wait_for_screen(&workit, &"x1".into(), &fresh).contains(&fresh), "nothing was saved, so nothing to resume");
}

#[test]
fn a_restarted_server_resumes_the_agents_that_were_running_each_in_its_own_sandbox() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    let session = SessionId::new();
    launch_as(&mut workit, id.clone(), "x1".into(), session.clone());
    wait_for_screen(&workit, &"x1".into(), "told:");
    drop(workit);

    let workit = start(&dir);

    let screen = wait_for_screen(&workit, &"x1".into(), &format!("agent --resume {session}"));
    assert!(screen.contains(&format!("agent --resume {session}")), "{screen}");
}

fn added(dir: &TempDir, account: &str) -> AccountName {
    let accounts = AccountStore { user_home: user_home(dir), folder: dir.path().join("home/accounts"), programs: dir.path().into() };
    let account = account.parse().unwrap();
    std::fs::create_dir_all(user_home(dir).join(".claude")).unwrap();
    std::fs::write(user_home(dir).join(".claude/settings.json"), "shared").unwrap();
    accounts.add(Harness::Claude, &account).unwrap();
    account
}

#[test]
fn an_agent_works_on_the_account_it_started_on_and_writes_to_no_other() {
    let dir = workdir();
    let work = added(&dir, "work");
    let (mut workit, id) = active_work(&dir);
    let sandbox = workit.launch(id.clone(), Some(work.clone())).unwrap();
    wait_for_screen(&workit, &sandbox, "told:");
    let own = user_home(&dir).join(".claude");
    run(&workit, &sandbox, &format!("touch $CLAUDE_CONFIG_DIR/mine {}/theirs; cat $CLAUDE_CONFIG_DIR/settings.json > read; echo >> $CLAUDE_CONFIG_DIR/settings.json; echo tried", own.display()));
    assert!(eventually(|| screen_text(&workit, &sandbox).lines().any(|line| line == "tried")));
    assert!(dir.path().join("home/accounts/claude/work/mine").exists() && !own.join("theirs").exists());
    assert_eq!(std::fs::read_to_string(dir.path().join("home/workspaces").join(id.to_string()).join("read")).unwrap(), "shared");
    assert_eq!(std::fs::read_to_string(own.join("settings.json")).unwrap(), "shared", "the settings accounts share are not an agent's to change");
    let line = workit.overview().unwrap().works.remove(0);
    assert_eq!(line.agent.unwrap().account, "work".parse().unwrap());

    let session = agent_in(&workit, &id.workspace()).unwrap().1.session;
    workit.stop(id.clone()).unwrap();
    assert!(workit.launch(id.clone(), Some("claude".parse().unwrap())).is_err(), "its conversation is kept on the other account");
    assert_eq!(workit.launch(id, None).unwrap(), sandbox, "an agent keeps its sandbox");
    let resumed = format!("agent --resume {session}");
    assert!(wait_for_screen(&workit, &sandbox, &resumed).contains(&resumed));
}

#[test]
fn an_agent_starts_on_no_account_that_was_not_added_nor_one_workit_cannot_show() {
    let dir = workdir();
    let (mut workit, id) = active_work(&dir);
    for account in ["wrok", "codex"] {
        assert!(workit.launch(id.clone(), Some(account.parse().unwrap())).is_err(), "{account}");
        assert!(workit.load().unwrap().sandboxes.is_empty(), "a refused launch leaves no conversation");
    }
}

#[test]
fn a_restarted_server_leaves_off_only_the_agents_whose_account_is_gone() {
    let dir = workdir();
    let work = added(&dir, "work");
    let (mut workit, id) = active_work(&dir);
    workit.launch(id.clone(), Some(work)).unwrap();
    workit.launch_desk().unwrap();
    drop(workit);
    std::fs::remove_dir_all(dir.path().join("home/accounts/claude/work")).unwrap();

    let state = start(&dir).load().unwrap();

    assert_eq!(state.all_running().map(|(_, sandbox)| sandbox.workspace.clone()).collect::<Vec<_>>(), [desk::workspace()]);
    assert!(state.agent_in(&id.workspace()).is_some());
}

#[test]
fn a_restarted_server_leaves_off_an_agent_whose_account_it_can_no_longer_show() {
    let dir = workdir();
    let work = added(&dir, "work");
    let (mut workit, id) = active_work(&dir);
    workit.launch(id, Some(work)).unwrap();
    drop(workit);
    let accounts = dir.path().join("home/accounts");
    std::fs::create_dir_all(accounts.join("codex")).unwrap();
    std::fs::rename(accounts.join("claude/work"), accounts.join("codex/work")).unwrap();

    assert!(start(&dir).load().unwrap().all_running().next().is_none());
}

#[test]
fn the_desk_works_in_its_own_folder_and_resumes_after_a_restart() {
    let dir = workdir();
    let mut workit = start(&dir);
    let sandbox = workit.launch_desk().unwrap();
    let session = agent_in(&workit, &desk::workspace()).map(|(_, agent)| agent.session).expect("the Desk's conversation is recorded");
    let started = wait_for_screen(&workit, &sandbox, "told: # workit: welcome");
    assert!(started.contains(&format!("agent --session-id {session}")), "{started}");
    assert!(started.contains("told: # workit: welcome"), "with no project yet, the Desk greets the person: {started}");
    workit.input(&sandbox, b"touch desk-file ../outside\n".to_vec()).unwrap();
    let desk = dir.path().join("home/desk");
    assert!(eventually(|| desk.join("desk-file").exists()), "the Desk writes in its folder");
    assert!(!dir.path().join("home/outside").exists(), "and nowhere else in the home");
    drop(workit);

    let workit = start(&dir);

    let resumed = format!("agent --resume {session}");
    assert!(wait_for_screen(&workit, &sandbox, &resumed).contains(&resumed));
}

#[test]
fn claude_code_draws_fullscreen_even_once_it_gave_fullscreen_up_on_this_machine() {
    let dir = workdir();
    let mut workit = start(&dir);
    let sandbox = workit.launch_desk().unwrap();
    wait_for_screen(&workit, &sandbox, "You are the Desk");
    workit.input(&sandbox, b"echo $CLAUDE_CODE_NO_FLICKER > flicker\n".to_vec()).unwrap();
    let flicker = dir.path().join("home/desk/flicker");
    assert!(eventually(|| std::fs::read_to_string(&flicker).is_ok_and(|text| text == "1\n")));
}

#[test]
fn the_desk_greets_no_one_once_there_is_a_project() {
    let dir = workdir();
    let (mut workit, _) = active_work(&dir);
    let sandbox = workit.launch_desk().unwrap();
    let started = wait_for_screen(&workit, &sandbox, "You are the Desk");
    assert!(!started.contains("told:"), "{started}");
}

#[test]
fn a_sandbox_reaches_the_socket_its_server_makes_later_even_with_the_home_under_tmp() {
    let (dir, home) = (workdir(), tempfile::tempdir_in("/tmp").unwrap());
    let mut workit = start_at(&dir, home.path().to_owned());
    let sandbox = workit.launch_desk().unwrap();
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
    let sandbox = workit.launch_desk().unwrap();
    wait_for_screen(&workit, &sandbox, "You are the Desk");
    let click = Mouse { action: MouseAction::Press, button: Some(MouseButton::Left), col: 2, row: 3 };
    workit.send(&sandbox, Input::Mouse(click)).unwrap();
    assert!(!workit.screen(&sandbox, 80, 24, None).unwrap().frame.mouse, "a screen says the mouse is free for a person's selection");
    let asks_and_reads = "stty raw -echo; printf '\\033[?1000h\\033[?1006h'; dd bs=1 count=9 of=heard 2>/dev/null\n";
    workit.input(&sandbox, asks_and_reads.as_bytes().to_vec()).unwrap();

    let heard = dir.path().join("home/desk/heard");
    let read = || std::fs::read(&heard).unwrap_or_default();
    assert!(eventually(|| workit.send(&sandbox, Input::Mouse(click)).is_ok() && read().len() == 9), "{}", screen_text(&workit, &sandbox));
    assert_eq!(read(), b"\x1b[<0;3;4M", "a left press at the third column of the fourth row, in SGR");
    assert!(workit.screen(&sandbox, 80, 24, None).unwrap().frame.mouse, "and then that the program reads it");
}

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
    let sandbox = workit.launch_desk().unwrap();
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
    let sandbox = workit.launch_desk().unwrap();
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

fn shell(dir: &TempDir) -> (Workit, SandboxId) {
    let mut workit = start(dir);
    let sandbox = workit.launch_desk().unwrap();
    assert!(eventually(|| text(&view(&mut workit, &sandbox, None)).contains("You are the Desk")));
    (workit, sandbox)
}

fn view(workit: &mut Workit, sandbox: &SandboxId, since: Option<u64>) -> View {
    workit.screen(sandbox, 80, 24, since).unwrap()
}

fn text(view: &View) -> String {
    view.frame.lines().join("\n")
}

fn run(workit: &Workit, sandbox: &SandboxId, command: &str) {
    workit.input(sandbox, format!("{command}\n").into_bytes()).unwrap();
}

fn events_after(workit: &mut Workit, sandbox: &SandboxId, printed: &str, at: usize) -> Vec<Event> {
    let next = view(workit, sandbox, None).next;
    run(workit, sandbox, &format!("printf '{printed}'; echo; echo printed-{at}"));
    let mut events = Vec::new();
    let mut since = Some(next);
    eventually(|| {
        let seen = view(workit, sandbox, since);
        let printed = text(&seen).lines().any(|line| line == format!("printed-{at}"));
        events.extend(seen.events);
        since = Some(seen.next);
        printed
    });
    events
}

#[test]
fn what_a_program_writes_reaches_the_person_watching_as_it_meant_it() {
    let dir = workdir();
    let (mut workit, sandbox) = shell(&dir);
    let cases: [(&str, &[Event]); 4] = [
        ("\\033]52;c;aGk=\\007", &[Event::Clipboard("hi".into())]),
        ("\\033]52;c;?\\007", &[]),
        ("\\033]52;p;b3RoZXI=\\033\\\\", &[Event::Clipboard("other".into())]),
        ("\\007", &[]),
    ];
    for (at, (printed, expected)) in cases.into_iter().enumerate() {
        assert_eq!(events_after(&mut workit, &sandbox, printed, at), expected, "{printed}");
    }
}

#[test]
fn what_a_program_did_while_no_one_watched_reaches_no_one() {
    let dir = workdir();
    let (mut workit, sandbox) = shell(&dir);
    run(&workit, &sandbox, "printf '\\033]52;c;aGk=\\007'; echo copied");
    assert!(eventually(|| workit.peek(&sandbox).unwrap().lines().iter().any(|line| line == "copied")));
    let first = view(&mut workit, &sandbox, None);
    assert!(first.events.is_empty(), "a first look sees nothing from before");
    assert!(view(&mut workit, &sandbox, Some(first.next)).events.is_empty(), "nor does the look after it");
}

#[test]
fn a_link_a_program_prints_stays_on_its_cells() {
    let dir = workdir();
    let (mut workit, sandbox) = shell(&dir);
    run(&workit, &sandbox, "printf 'see \\033]8;;https://example.com/a\\033\\\\here\\033]8;;\\033\\\\ now\\n'");
    let row = |view: &View| view.frame.lines().iter().position(|line| line == "see here now");
    assert!(eventually(|| row(&view(&mut workit, &sandbox, None)).is_some()));
    let seen = view(&mut workit, &sandbox, None);
    let cells = &seen.frame.cells[row(&seen).unwrap() * 80..][..12];
    let linked: Vec<Option<&str>> = cells.iter().map(|cell| cell.link.map(|at| seen.frame.links[usize::from(at)].as_str())).collect();
    let here = Some("https://example.com/a");
    assert_eq!(linked, [None, None, None, None, here, here, here, here, None, None, None, None]);
}

#[test]
fn the_wheel_scrolls_back_through_what_left_the_screen_and_typing_returns() {
    let dir = workdir();
    let (mut workit, sandbox) = shell(&dir);
    run(&workit, &sandbox, "seq 1 100");
    assert!(eventually(|| text(&view(&mut workit, &sandbox, None)).contains("\n100\n")));
    workit.send(&sandbox, Input::Scroll(-30)).unwrap();
    let back = view(&mut workit, &sandbox, None);
    assert_eq!(back.frame.scrolled, 30);
    assert!(!text(&back).contains("\n100\n"), "the latest output is below");
    workit.send(&sandbox, Input::Key(Key::new(KeyCode::Char('x')))).unwrap();
    assert!(eventually(|| view(&mut workit, &sandbox, None).frame.scrolled == 0));
}

fn heard(dir: &TempDir, workit: &Workit, sandbox: &SandboxId, modes: &str, input: Input, count: usize) -> Vec<u8> {
    let heard = dir.path().join("home/desk/heard");
    let _ = std::fs::remove_file(&heard);
    run(workit, sandbox, &format!("stty raw -echo; printf '{modes}'; dd bs=1 count={count} of=heard 2>/dev/null; stty sane"));
    std::thread::sleep(Duration::from_millis(300));
    workit.send(sandbox, input).unwrap();
    let read = || std::fs::read(&heard).unwrap_or_default();
    eventually(|| read().len() == count);
    read()
}

#[test]
fn what_a_person_does_reaches_the_program_as_it_asked_for_it() {
    let dir = workdir();
    let (workit, sandbox) = shell(&dir);
    let shift_enter = || Input::Key(Key::new(KeyCode::Enter).modifiers(KeyModifiers::SHIFT));
    let cases: [(&str, &str, Input, &[u8]); 5] = [
        ("legacy keys", "", shift_enter(), b"\r"),
        ("kitty keys", "\\033[>1u", shift_enter(), b"\x1b[13;2u"),
        ("a paste to a program that takes none", "", Input::Paste("a\nb".into()), b"a\rb"),
        ("a paste", "\\033[?2004h", Input::Paste("a\nb".into()), b"\x1b[200~a\nb\x1b[201~"),
        ("an image", "\\033[?2004h", Input::Image { bytes: b"png".to_vec(), kind: ImageKind::Png }, b"\x1b[200~/tmp/workit-paste-1.png\x1b[201~"),
    ];
    for (what, modes, input, expected) in cases {
        assert_eq!(heard(&dir, &workit, &sandbox, modes, input, expected.len()), expected, "{what}");
        run(&workit, &sandbox, "printf '\\033[<u\\033[?2004l'");
    }
    run(&workit, &sandbox, "cp /tmp/workit-paste-1.png pasted");
    let pasted = dir.path().join("home/desk/pasted");
    assert!(eventually(|| std::fs::read(&pasted).is_ok_and(|bytes| bytes == b"png")), "the image is a file the program can read");
}

#[test]
fn a_sandbox_names_its_terminal_so_programs_turn_on_what_it_does() {
    let dir = workdir();
    let (workit, sandbox) = shell(&dir);
    run(&workit, &sandbox, "echo $TERM_PROGRAM > terminal");
    let terminal = dir.path().join("home/desk/terminal");
    assert!(eventually(|| std::fs::read_to_string(&terminal).is_ok_and(|text| text == "ghostty\n")));
}

fn shown(workit: &mut Workit, sandbox: &SandboxId, wanted: &str) -> bool {
    text(&view(workit, sandbox, None)).contains(wanted) && workit.peek(sandbox).unwrap().lines().join("\n").contains(wanted)
}

#[test]
fn a_screen_still_being_drawn_is_shown_only_once_whole_or_overdue() {
    let dir = workdir();
    let (mut workit, sandbox) = shell(&dir);
    let draws = "clear; echo whole; sleep 0.5; printf '\\033[?2026h\\033[Hhalf-'; touch drawing; read _; printf 'drawn\\033[?2026l'; read _";
    let drawing = dir.path().join("home/desk/drawing");

    run(&workit, &sandbox, draws);
    assert!(eventually(|| drawing.exists()));
    std::thread::sleep(Duration::from_millis(100));
    assert!(shown(&mut workit, &sandbox, "whole"), "the screen from before stays: {}", screen_text(&workit, &sandbox));
    run(&workit, &sandbox, "");
    assert!(eventually(|| shown(&mut workit, &sandbox, "drawn")), "{}", screen_text(&workit, &sandbox));

    std::fs::remove_file(&drawing).unwrap();
    run(&workit, &sandbox, "");
    run(&workit, &sandbox, draws);
    assert!(eventually(|| drawing.exists()));
    assert!(eventually(|| shown(&mut workit, &sandbox, "half-")), "a program that never finishes is shown as it is");
}
