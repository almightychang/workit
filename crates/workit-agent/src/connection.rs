//! A conversation held without a terminal: what is asked of an agent
//! program, and what it does, the same whichever harness it is. Each
//! program speaks JSON lines of its own; a `Protocol` puts them into these
//! words and does no IO, so what passed once can be played again.

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::Value;
use workit_core::SessionId;

/// How long a program may take to end by itself once nothing more is said:
/// until it has, its conversation cannot be resumed.
const GRACE: Duration = Duration::from_secs(2);

/// Something the agent did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// It said more of the message `id`.
    Text { id: String, delta: String },
    /// It uses a tool, or is through with it.
    Tool { id: String, title: String, state: Progress },
    /// It waits for a person to allow this, or not.
    Ask { id: String, question: String },
    TurnEnded(Outcome),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Running,
    Done,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done,
    Interrupted,
    Failed { cause: Cause, message: String },
}

/// What a person can do about a turn that failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// Sign in to the account again.
    SignedOut,
    /// Wait for the account's limit to reset.
    LimitReached,
    Other,
}

/// How one program is spoken to: each request as the messages that make it,
/// and each message it sends as what it means.
pub(crate) trait Protocol: Send {
    /// What opens the conversation, before anything is said in it.
    fn open(&mut self) -> Vec<Value>;
    fn send(&mut self, text: &str) -> Vec<Value>;
    fn answer(&mut self, question: &str, allow: bool) -> Vec<Value>;
    fn interrupt(&mut self) -> Vec<Value>;
    fn hear(&mut self, message: &Value) -> Heard;
}

/// What a message meant.
#[derive(Default)]
pub(crate) struct Heard {
    /// The conversation is open, or why it cannot be.
    pub opened: Option<Result<SessionId, String>>,
    pub events: Vec<Event>,
    /// What the program is to be told at once.
    pub replies: Vec<Value>,
}

impl From<Event> for Heard {
    fn from(event: Event) -> Heard {
        Heard { events: vec![event], ..Heard::default() }
    }
}

/// Opens a connection: the words that run the agent's program, and how to
/// speak to it.
pub struct Connector {
    pub command_line: Vec<String>,
    pub(crate) protocol: Box<dyn Protocol>,
    pub(crate) first: Option<String>,
}

impl Connector {
    /// Runs `command`, the command line as its caller confines it, waits
    /// until the conversation is open, and says what is to be read first.
    /// What the agent does from then on goes to `events`, which closes when
    /// the program ends.
    pub fn connect(self, mut command: Command, events: Sender<Event>) -> io::Result<Connection> {
        let mut program = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let input = program.stdin.take().expect("its stdin is piped");
        let mut output = Output { lines: BufReader::new(program.stdout.take().expect("its stdout is piped")).lines() };
        let mut line = Line { protocol: self.protocol, input: Some(input), in_turn: false };
        let mut connection = match line.open(&mut output) {
            Ok((session, missed)) => {
                let line = Arc::new(Mutex::new(line));
                let ended = listen(Arc::clone(&line), output, missed, events);
                Connection { session, line, ended, program }
            }
            Err(error) => {
                end(&mut program);
                return Err(error);
            }
        };
        if let Some(first) = self.first {
            connection.send(&first)?;
        }
        Ok(connection)
    }
}

/// A program holding a conversation; it ends with this.
pub struct Connection {
    /// The conversation's id, by which it is resumed.
    pub session: SessionId,
    line: Arc<Mutex<Line>>,
    /// Closes once the program wrote its last.
    ended: Receiver<()>,
    program: Child,
}

impl Connection {
    pub fn send(&mut self, text: &str) -> io::Result<()> {
        let mut line = self.line();
        line.in_turn = true;
        let messages = line.protocol.send(text);
        line.write(messages)
    }

    /// Allows what an `Ask` asks, or not.
    pub fn answer(&mut self, question: &str, allow: bool) -> io::Result<()> {
        let mut line = self.line();
        let messages = line.protocol.answer(question, allow);
        line.write(messages)
    }

    /// Has the agent leave off what it does; its turn ends soon after.
    pub fn interrupt(&mut self) -> io::Result<()> {
        let mut line = self.line();
        let messages = line.protocol.interrupt();
        line.write(messages)
    }

    fn line(&self) -> std::sync::MutexGuard<'_, Line> {
        self.line.lock().expect("no one panics while speaking")
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.line().input = None;
        let _ = self.ended.recv_timeout(GRACE);
        end(&mut self.program);
    }
}

fn end(program: &mut Child) {
    let _ = program.kill();
    let _ = program.wait();
}

/// The way to the program, and what was said on it so far.
struct Line {
    protocol: Box<dyn Protocol>,
    /// None once nothing more is said.
    input: Option<ChildStdin>,
    in_turn: bool,
}

impl Line {
    /// Opens the conversation, and returns its id and what the agent did
    /// meanwhile.
    fn open(&mut self, output: &mut Output) -> io::Result<(SessionId, VecDeque<Event>)> {
        let messages = self.protocol.open();
        self.write(messages)?;
        let mut missed = VecDeque::new();
        for message in output {
            let heard = self.hear(&message)?;
            missed.extend(heard.events);
            match heard.opened {
                Some(Ok(session)) => return Ok((session, missed)),
                Some(Err(why)) => return Err(io::Error::other(why)),
                None => {}
            }
        }
        let said = missed.into_iter().find_map(|event| match event {
            Event::TurnEnded(Outcome::Failed { message, .. }) => Some(message),
            _ => None,
        });
        Err(io::Error::other(said.unwrap_or_else(|| "the agent program ended before the conversation opened".into())))
    }

    fn hear(&mut self, message: &Value) -> io::Result<Heard> {
        let mut heard = self.protocol.hear(message);
        self.write(std::mem::take(&mut heard.replies))?;
        if heard.events.iter().any(|event| matches!(event, Event::TurnEnded(_))) {
            self.in_turn = false;
        }
        Ok(heard)
    }

    fn write(&mut self, messages: Vec<Value>) -> io::Result<()> {
        if messages.is_empty() {
            return Ok(());
        }
        let input = self.input.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        for message in messages {
            writeln!(input, "{message}")?;
        }
        input.flush()
    }
}

/// The messages the program writes; what is not one is passed over.
struct Output {
    lines: io::Lines<BufReader<ChildStdout>>,
}

impl Iterator for Output {
    type Item = Value;

    fn next(&mut self) -> Option<Value> {
        self.lines.by_ref().map_while(Result::ok).find_map(|line| serde_json::from_str(&line).ok())
    }
}

/// Passes on what the agent does until its program ends, which ends the turn
/// it was in. What it returns closes then.
fn listen(line: Arc<Mutex<Line>>, output: Output, missed: VecDeque<Event>, events: Sender<Event>) -> Receiver<()> {
    let (listening, ended) = mpsc::channel();
    thread::spawn(move || {
        let _listening: Sender<()> = listening;
        let pass_on = |event| events.send(event).unwrap_or(());
        missed.into_iter().for_each(pass_on);
        for message in output {
            match line.lock().expect("no one panics while speaking").hear(&message) {
                Ok(heard) => heard.events.into_iter().for_each(pass_on),
                Err(_) => break,
            }
        }
        if line.lock().expect("no one panics while speaking").in_turn {
            pass_on(Event::TurnEnded(Outcome::Failed { cause: Cause::Other, message: "the agent program ended".into() }));
        }
    });
    ended
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use serde_json::json;

    use super::*;

    /// Opens at the first message, and says nothing of itself.
    struct Bare;

    impl Protocol for Bare {
        fn open(&mut self) -> Vec<Value> {
            vec![json!("open")]
        }
        fn send(&mut self, text: &str) -> Vec<Value> {
            vec![json!(text)]
        }
        fn answer(&mut self, _: &str, _: bool) -> Vec<Value> {
            Vec::new()
        }
        fn interrupt(&mut self) -> Vec<Value> {
            Vec::new()
        }
        fn hear(&mut self, message: &Value) -> Heard {
            match message.as_str() {
                Some("opened") => Heard { opened: Some(Ok("the-session".into())), ..Heard::default() },
                Some(text) => Event::Text { id: "1".into(), delta: text.into() }.into(),
                None => Heard::default(),
            }
        }
    }

    fn open(script: &str, first: Option<&str>) -> (io::Result<Connection>, Receiver<Event>) {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        let (events, heard) = mpsc::channel();
        let connector = Connector { command_line: Vec::new(), protocol: Box::new(Bare), first: first.map(str::to_owned) };
        (connector.connect(command, events), heard)
    }

    #[test]
    fn a_program_that_ends_in_a_turn_fails_the_turn() {
        let (connection, heard) = open(r#"read open; echo '"opened"'; read first; echo "$first"; echo not json; exit"#, Some("hello"));
        assert_eq!(connection.unwrap().session, "the-session");
        let events: Vec<_> = heard.iter().collect();
        assert!(matches!(&events[..], [Event::Text { delta, .. }, Event::TurnEnded(Outcome::Failed { cause: Cause::Other, .. })] if delta == "hello"), "{events:?}");
    }

    #[test]
    fn a_program_that_ends_before_the_conversation_opens_is_an_error() {
        assert!(open("read open", None).0.is_err());
    }

    #[test]
    fn a_program_ends_with_its_connection_by_itself_or_not() {
        for script in ["read open; echo '\"opened\"'; cat > /dev/null", "read open; echo '\"opened\"'; exec sleep 60"] {
            let (connection, heard) = open(script, None);
            drop(connection.unwrap());
            assert_eq!(heard.recv_timeout(Duration::from_secs(1)), Err(mpsc::RecvTimeoutError::Disconnected));
        }
    }
}
