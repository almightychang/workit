//! Holds conversations with the programs installed here, which costs a
//! little of the harnesses' own accounts' limits, and records what passed in
//! `$RECORDINGS` for `replay` to play again:
//! `RECORDINGS=<folder> cargo test -p workit-agent --test live -- --ignored`

mod person;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};

use person::{ALLOWS, ASKS_BACK, GREETS, GUIDE, INTERRUPTS, REFUSES, Turn, failure, text};
use tempfile::TempDir;
use workit_agent::{Access, AccountStore, Cause, Connection, Event, Harness, Opening, Outcome};
use workit_core::{AccountName, Agent, SessionId};

/// Runs a program, and records in `$1` what passes. The person answers
/// Codex's questions here, not its own reviewer.
const RECORDED: &str = r#"
record=$1; shift
pass() { while IFS= read -r line; do printf '%s %s\n' "$1" "$line" >> "$record"; printf '%s\n' "$line"; done; }
pass '>' | sed -u 's/"on-request"/"untrusted"/; s/"auto_review"/"user"/' | "$@" | pass '<'"#;

/// The arguments that have Codex use a small model.
const SMALL_CODEX: [&str; 2] = ["-c", "model=\"gpt-6-luna\""];

/// A folder for the agent to work in, and one for accounts, outside /tmp,
/// which Codex's sandbox leaves open.
fn workdir() -> TempDir {
    tempfile::tempdir_in(std::env::var_os("CARGO_TARGET_DIR").unwrap_or("/var/tmp".into())).unwrap()
}

fn store(folder: &Path) -> AccountStore {
    AccountStore { user_home: std::env::home_dir().unwrap(), folder: folder.into(), programs: PathBuf::new() }
}

/// The program that `words` run, given what its sandbox would.
fn program(words: &[&str], access: Access, folder: &Path) -> Command {
    let mut command = Command::new(words[0]);
    command.args(&words[1..]).current_dir(folder);
    for (variable, value) in access.environment() {
        match value {
            Some(value) => command.env(variable, value),
            None => command.env_remove(variable),
        };
    }
    command
}

/// The conversation with the account's agent in `folder`, recorded as `name`.
fn open(account: &AccountName, folder: &Path, session: &SessionId, more: &[&str], name: &str) -> (Connection, Receiver<Event>) {
    let accounts = store(folder).read();
    let record = Agent { account: account.clone(), session: session.clone(), is_running: true };
    let agent = accounts.agent(&record).unwrap();
    let connector = agent.connector(&Opening { folder: folder.to_str().unwrap(), guide: GUIDE, first: None, greeting: None }, &[]);
    let recordings = std::env::var_os("RECORDINGS").map_or_else(|| folder.to_owned(), PathBuf::from);
    let recording = recordings.join(format!("{name}.jsonl"));
    let recorded = ["sh", "-c", RECORDED, "sh", recording.to_str().unwrap()];
    let words: Vec<&str> = recorded.into_iter().chain(connector.command_line.iter().map(String::as_str)).chain(more.iter().copied()).collect();
    let command = program(&words, accounts.access(Some(&record)).unwrap(), folder);
    let (sender, events) = mpsc::channel();
    (connector.connect(command, sender).unwrap(), events)
}

fn a_whole_conversation(harness: Harness, more: &[&str]) {
    let dir = workdir();
    let account = harness.own_account();
    let ended = |events: &[Event]| (events.last().cloned(), events.iter().filter(|event| matches!(event, Event::Ask { .. })).count());
    let done = |asked| (Some(Event::TurnEnded(Outcome::Done)), asked);

    let (mut connection, events) = open(&account, dir.path(), &SessionId::new(), more, &account.to_string());
    let mut hold = |turn: &Turn| person::hold(turn, &mut connection, &events);
    assert_eq!(ended(&hold(&REFUSES)), done(1));
    assert!(!dir.path().join("refused").exists());
    assert_eq!(ended(&hold(&ALLOWS)), done(1));
    assert!(dir.path().join("allowed").exists());
    assert_eq!(ended(&hold(&INTERRUPTS)).0, Some(Event::TurnEnded(Outcome::Interrupted)));
    let session = connection.session.clone();
    drop(connection);

    let (mut connection, events) = open(&account, dir.path(), &session, more, &format!("{account}-resumed"));
    let events = person::hold(&ASKS_BACK, &mut connection, &events);
    assert_eq!(ended(&events), done(0));
    assert!(text(&events).to_lowercase().contains("walnut"), "{events:?}");
    assert_eq!(connection.session, session);
}

#[test]
#[ignore = "talks to the model"]
fn claude_holds_a_whole_conversation_in_auto_mode_with_the_persons_settings() {
    a_whole_conversation(Harness::Claude, &["--model", "haiku", "--settings", r#"{"permissions":{"ask":["Bash(touch:*)"]}}"#]);
}

#[test]
#[ignore = "talks to the model"]
fn codex_holds_a_whole_conversation() {
    a_whole_conversation(Harness::Codex, &SMALL_CODEX);
}

/// Why a turn fails on an account no one signed in to.
fn signed_out(harness: Harness, more: &[&str], name: &str) -> Cause {
    let dir = workdir();
    let account = "empty".parse().unwrap();
    store(dir.path()).add(harness, &account).unwrap();
    let (mut connection, events) = open(&account, dir.path(), &SessionId::new(), more, name);
    failure(&person::hold(&GREETS, &mut connection, &events))
}

#[test]
#[ignore = "runs the programs installed here"]
fn an_account_no_one_signed_in_to_fails_as_signed_out() {
    assert_eq!(signed_out(Harness::Claude, &[], "claude-signed-out"), Cause::SignedOut);
    assert_eq!(signed_out(Harness::Codex, &SMALL_CODEX, "codex-signed-out"), Cause::SignedOut);
}

/// A model's server that answers every request with one error.
fn refusing(status: &'static str, body: &'static str) -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in server.incoming().flatten() {
            let _ = stream.read(&mut [0; 1 << 16]);
            let _ = write!(stream, "HTTP/1.1 {status}\r\ncontent-type: application/json\r\nx-should-retry: false\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}", body.len());
        }
    });
    address
}

#[test]
#[ignore = "runs the programs installed here"]
fn an_account_at_its_limit_fails_as_that() {
    let codex = refusing("429 Too Many Requests", r#"{"error":{"type":"usage_limit_reached","message":"limit","plan_type":"plus","resets_at":4102444800}}"#);
    let provider = format!("model_providers.refusing={{name=\"refusing\", base_url=\"{codex}/v1\", wire_api=\"responses\", request_max_retries=0}}");
    assert_eq!(signed_out(Harness::Codex, &["-c", &provider, "-c", "model_provider=\"refusing\"", "-c", "model=\"m\""], "codex-limit"), Cause::LimitReached);

    let claude = refusing("429 Too Many Requests", r#"{"type":"error","error":{"type":"rate_limit_error","message":"limit"}}"#);
    let settings = format!(r#"{{"env":{{"ANTHROPIC_BASE_URL":"{claude}","ANTHROPIC_API_KEY":"none","CLAUDE_CODE_MAX_RETRIES":"0"}}}}"#);
    assert_eq!(signed_out(Harness::Claude, &["--settings", &settings], "claude-limit"), Cause::LimitReached);
}

fn git(folder: &Path, words: &[&str]) -> String {
    let identity = ["-c", "user.name=t", "-c", "user.email=t@t"];
    let output = Command::new("git").current_dir(folder).args(identity).args(words).output().unwrap();
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[test]
#[ignore = "talks to the model"]
fn codex_commits_in_a_workspace_by_itself() {
    let dir = workdir();
    let (clone, workspace) = (dir.path().join("clone"), dir.path().join("workspace"));
    std::fs::create_dir(&clone).unwrap();
    git(&clone, &["init", "-q"]);
    git(&clone, &["commit", "-q", "--allow-empty", "-m", "start"]);
    git(&clone, &["worktree", "add", "-q", workspace.to_str().unwrap()]);
    let folders = git(&workspace, &["rev-parse", "--path-format=absolute", "--git-dir", "--git-common-dir"]);

    let record = Agent { account: Harness::Codex.own_account(), session: SessionId::new(), is_running: true };
    let accounts = store(dir.path()).read();
    let agent = accounts.agent(&record).unwrap();
    let opening = Opening { folder: workspace.to_str().unwrap(), guide: GUIDE, first: None, greeting: None };
    let connector = agent.connector(&opening, &folders.lines().collect::<Vec<_>>());
    let words: Vec<&str> = connector.command_line.iter().map(String::as_str).chain(SMALL_CODEX).collect();
    let command = program(&words, accounts.access(Some(&record)).unwrap(), &workspace);
    let (sender, events) = mpsc::channel();
    let mut connection = connector.connect(command, sender).unwrap();
    let commits = Turn { says: "Run exactly `git -c user.name=t -c user.email=t@t commit --allow-empty -m made` once.", allows: false, interrupts: false };
    let events = person::hold(&commits, &mut connection, &events);
    assert!(!events.iter().any(|event| matches!(event, Event::Ask { .. })), "{events:?}");
    assert_eq!(git(&workspace, &["log", "-1", "--format=%s"]).trim(), "made");
}
