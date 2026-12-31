//! Holds conversations with programs that say again what the real ones
//! said, recorded by `live`: `>` is what workit wrote, `<` what the program
//! did. The same person says the same things, so workit must write the same
//! again.

mod person;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc;

use person::{ALLOWS, ASKS_BACK, GREETS, GUIDE, INTERRUPTS, REFUSES, Turn, failure, said};
use serde_json::Value;
use workit_agent::{Accounts, Cause, Event, Harness, Opening};
use workit_core::{Agent, SessionId};

/// Plays the recording `$1`, and keeps what it is told in `$2`.
const PROGRAM: &str = r#"
while IFS= read -r line <&3; do
    case $line in
        '> '*) IFS= read -r told && printf '%s\n' "$told" >> "$2" ;;
        '< '*) printf '%s\n' "${line#< }" ;;
    esac
done 3< "$1""#;

/// Holds the recorded conversation, and returns what the agent did in each
/// turn.
/// `saved` is where the program saved the conversation it goes on with, and
/// its id.
fn replay(harness: Harness, name: &str, saved: Option<(&str, &str)>, turns: &[Turn]) -> Vec<Vec<Event>> {
    let recording = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/recordings/{name}.jsonl"));
    let folder = tempfile::tempdir().unwrap();
    let told = folder.path().join("told");
    let accounts = Accounts { user_home: folder.path().into(), folder: folder.path().into(), programs: PathBuf::new() };
    if let Some((file, _)) = saved {
        let file = folder.path().join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "").unwrap();
    }
    let session = saved.map_or_else(SessionId::new, |(_, session)| session.into());
    let agent = accounts.agent(&Agent { account: harness.own_account(), session, is_running: true }).unwrap();
    let connector = agent.connector(&Opening { folder: "/w", guide: GUIDE, first: None, greeting: None }, &[]);

    let mut program = Command::new("sh");
    program.args(["-c", PROGRAM, "sh"]).args([&recording, &told]);
    let (events, heard) = mpsc::channel();
    let mut connection = connector.connect(program, events).unwrap();
    let done = turns.iter().map(|turn| person::hold(turn, &mut connection, &heard)).collect();
    drop(connection);

    let recorded = std::fs::read_to_string(recording).unwrap();
    assert_eq!(messages(std::fs::read_to_string(told).unwrap().lines()), messages(recorded.lines().filter_map(|line| line.strip_prefix("> "))));
    done
}

fn messages<'a>(lines: impl Iterator<Item = &'a str>) -> Vec<Value> {
    lines.map(|line| serde_json::from_str(line).unwrap()).collect()
}

/// What was done with tools, asked, and how it ended, without what was said.
fn deeds(events: &[Event]) -> Vec<String> {
    let deed = |event: &Event| match event {
        Event::Text { .. } => None,
        Event::Tool { title, state, .. } => Some(format!("{state:?} {title}")),
        Event::Ask { question, .. } => Some(format!("Ask {question}")),
        Event::TurnEnded(outcome) => Some(format!("{outcome:?}")),
    };
    events.iter().filter_map(deed).collect()
}

#[test]
fn claude_asks_and_is_refused_allowed_and_interrupted() {
    let turns = replay(Harness::Claude, "claude", None, &[REFUSES, ALLOWS, INTERRUPTS]);
    assert_eq!(deeds(&turns[0]), ["Running Bash: touch refused", "Ask Bash: touch refused", "Failed Bash: touch refused", "Done"]);
    assert_eq!(deeds(&turns[1]), ["Running Bash: touch allowed", "Ask Bash: touch allowed", "Done Bash: touch allowed", "Done"]);
    assert_eq!(deeds(&turns[2]), ["Running Bash: sleep 50; touch late", "Failed Bash: sleep 50; touch late", "Interrupted"]);
    assert!(said(&turns[0]).contains("refused"));
}

#[test]
fn codex_asks_and_is_refused_allowed_and_interrupted() {
    let turns = replay(Harness::Codex, "codex", None, &[REFUSES, ALLOWS, INTERRUPTS]);
    let of = |deed: &str, command: &str| format!("{deed} /bin/zsh -lc '{command}'");
    let refused = "touch refused";
    assert_eq!(deeds(&turns[0]), [of("Running", refused), of("Ask", refused), of("Failed", refused), "Done".into()]);
    let allowed = "touch allowed";
    assert_eq!(deeds(&turns[1]), [of("Running", allowed), of("Ask", allowed), of("Done", allowed), "Done".into()]);
    let late = "sleep 50; touch late";
    assert_eq!(deeds(&turns[2]), [of("Running", late), of("Ask", late), of("Failed", late), "Interrupted".into()]);
    assert!(said(&turns[0]).contains("refused"));
}

#[test]
fn a_resumed_conversation_remembers() {
    let claude = replay(Harness::Claude, "claude-resumed", Some((".claude/projects/-w/the-session.jsonl", "the-session")), &[ASKS_BACK]);
    let thread = "01a2c60b-2655-7421-a24a-e809abb51804";
    let saved = format!(".codex/sessions/2026/12/30/rollout-2026-12-30T20-00-00-{thread}.jsonl");
    let codex = replay(Harness::Codex, "codex-resumed", Some((&saved, thread)), &[ASKS_BACK]);
    for turns in [claude, codex] {
        assert!(said(&turns[0]).to_lowercase().contains("walnut"));
    }
}

#[test]
fn a_failed_turn_tells_what_a_person_can_do_about_it() {
    let cause = |harness, name| failure(&replay(harness, name, None, &[GREETS])[0]);
    assert_eq!(cause(Harness::Claude, "claude-signed-out"), Cause::SignedOut);
    assert_eq!(cause(Harness::Codex, "codex-signed-out"), Cause::SignedOut);
    assert_eq!(cause(Harness::Claude, "claude-limit"), Cause::LimitReached);
    assert_eq!(cause(Harness::Codex, "codex-limit"), Cause::LimitReached);
}
