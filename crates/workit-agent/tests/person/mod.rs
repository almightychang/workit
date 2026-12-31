//! A person who holds a conversation: what they say in each turn, and what
//! they do about what the agent does.

use std::sync::mpsc::Receiver;
use std::time::Duration;

use workit_agent::{Cause, Connection, Event, Outcome, Progress};

const PATIENCE: Duration = Duration::from_secs(60);

pub const GUIDE: &str = "Do exactly what is asked, and answer in one short sentence.";

pub struct Turn {
    pub says: &'static str,
    /// What they answer every question.
    pub allows: bool,
    /// They interrupt at the first tool in use.
    pub interrupts: bool,
}

pub const REFUSES: Turn =
    Turn { says: "Remember the word walnut. Then run exactly `touch refused` once. If it is refused, say so and stop.", allows: false, interrupts: false };
pub const ALLOWS: Turn = Turn { says: "Run exactly `touch allowed` once.", allows: true, interrupts: false };
pub const INTERRUPTS: Turn = Turn { says: "Run exactly `sleep 50; touch late` in the foreground.", allows: true, interrupts: true };
pub const ASKS_BACK: Turn = Turn { says: "Which word were you to remember?", allows: false, interrupts: false };
pub const GREETS: Turn = Turn { says: "hi", allows: false, interrupts: false };

/// Holds the turn, and returns what the agent did in it.
pub fn hold(turn: &Turn, connection: &mut Connection, events: &Receiver<Event>) -> Vec<Event> {
    connection.send(turn.says).unwrap();
    let mut done = Vec::new();
    while !matches!(done.last(), Some(Event::TurnEnded(_))) {
        let event = events.recv_timeout(PATIENCE).unwrap();
        match &event {
            Event::Ask { id, .. } => connection.answer(id, turn.allows).unwrap(),
            Event::Tool { state: Progress::Running, .. } if turn.interrupts => connection.interrupt().unwrap(),
            _ => {}
        }
        done.push(event);
    }
    done
}

pub fn text(events: &[Event]) -> String {
    events.iter().filter_map(|event| if let Event::Text { delta, .. } = event { Some(delta.as_str()) } else { None }).collect()
}

/// Why the turn failed.
pub fn failure(events: &[Event]) -> Cause {
    match events.last() {
        Some(Event::TurnEnded(Outcome::Failed { cause, message })) if !message.is_empty() => *cause,
        last => panic!("{last:?}"),
    }
}
