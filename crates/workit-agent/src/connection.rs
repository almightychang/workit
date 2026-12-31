//! A conversation held without a terminal: what is asked of an agent
//! program, and what it does, the same whichever harness it is. Each
//! program has JSON messages of its own; a `Protocol` converts them to and
//! from these types and does no IO, so what passed once can be played again.

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::Value;
use workit_core::SessionId;

/// How long a program may take to end by itself once its input is closed:
/// until it has, its conversation cannot be resumed.
const GRACE: Duration = Duration::from_secs(2);

/// Something the agent did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// It wrote more of the message `id`.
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

/// One program's messages: those that make each request, and what each one
/// it sends means.
pub(crate) trait Protocol: Send {
    /// What opens the conversation, before the first `send`.
    fn open(&mut self) -> Vec<Value>;
    fn send(&mut self, text: &str) -> Vec<Value>;
    fn answer(&mut self, question: &str, allow: bool) -> Vec<Value>;
    fn interrupt(&mut self) -> Vec<Value>;
    fn receive(&mut self, message: &Value) -> Received;
}

/// What a message meant.
#[derive(Default)]
pub(crate) struct Received {
    /// The conversation is open, or why it cannot be.
    pub opened: Option<Result<SessionId, String>>,
    pub events: Vec<Event>,
    /// What to send back at once.
    pub replies: Vec<Value>,
}

impl From<Event> for Received {
    fn from(event: Event) -> Received {
        Received { events: vec![event], ..Received::default() }
    }
}

/// Opens a connection: the words that run the agent's program, and its
/// protocol.
pub struct Connector {
    pub command_line: Vec<String>,
    pub(crate) protocol: Box<dyn Protocol>,
    pub(crate) first: Option<String>,
}

impl Connector {
    /// Runs `command`, the command line as its caller confines it, waits
    /// until the conversation is open, and sends what is to be read first.
    /// What the agent does from then on goes to `events`, which closes when
    /// the program ends.
    pub fn connect(self, mut command: Command, events: Sender<Event>) -> io::Result<Connection> {
        let mut program = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let input = program.stdin.take().expect("its stdin is piped");
        let mut output = Output { lines: BufReader::new(program.stdout.take().expect("its stdout is piped")).lines() };
        let mut channel = Channel { protocol: self.protocol, input: Some(input), in_turn: false };
        let mut connection = match channel.open(&mut output) {
            Ok((session, early)) => {
                let channel = Arc::new(Mutex::new(channel));
                let ended = forward(Arc::clone(&channel), output, early, events);
                Connection { session, channel, ended, program }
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
    channel: Arc<Mutex<Channel>>,
    /// Closes once the program wrote its last.
    ended: Receiver<()>,
    program: Child,
}

impl Connection {
    pub fn send(&mut self, text: &str) -> io::Result<()> {
        let mut channel = self.channel();
        channel.in_turn = true;
        let messages = channel.protocol.send(text);
        channel.write(messages)
    }

    /// Allows what an `Ask` asks, or not.
    pub fn answer(&mut self, question: &str, allow: bool) -> io::Result<()> {
        let mut channel = self.channel();
        let messages = channel.protocol.answer(question, allow);
        channel.write(messages)
    }

    /// Has the agent leave off what it does; its turn ends soon after.
    pub fn interrupt(&mut self) -> io::Result<()> {
        let mut channel = self.channel();
        let messages = channel.protocol.interrupt();
        channel.write(messages)
    }

    fn channel(&self) -> std::sync::MutexGuard<'_, Channel> {
        self.channel.lock().expect("no one panics holding the channel")
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.channel().input = None;
        let _ = self.ended.recv_timeout(GRACE);
        end(&mut self.program);
    }
}

fn end(program: &mut Child) {
    let _ = program.kill();
    let _ = program.wait();
}

/// The program's input, and the state of the messages exchanged so far.
struct Channel {
    protocol: Box<dyn Protocol>,
    /// None once closed.
    input: Option<ChildStdin>,
    in_turn: bool,
}

impl Channel {
    /// Opens the conversation, and returns its id and what the agent did
    /// meanwhile.
    fn open(&mut self, output: &mut Output) -> io::Result<(SessionId, VecDeque<Event>)> {
        let messages = self.protocol.open();
        self.write(messages)?;
        let mut early = VecDeque::new();
        for message in output {
            let received = self.receive(&message)?;
            early.extend(received.events);
            match received.opened {
                Some(Ok(session)) => return Ok((session, early)),
                Some(Err(why)) => return Err(io::Error::other(why)),
                None => {}
            }
        }
        let error = early.into_iter().find_map(|event| match event {
            Event::TurnEnded(Outcome::Failed { message, .. }) => Some(message),
            _ => None,
        });
        Err(io::Error::other(error.unwrap_or_else(|| "the agent program ended before the conversation opened".into())))
    }

    fn receive(&mut self, message: &Value) -> io::Result<Received> {
        let mut received = self.protocol.receive(message);
        self.write(std::mem::take(&mut received.replies))?;
        if received.events.iter().any(|event| matches!(event, Event::TurnEnded(_))) {
            self.in_turn = false;
        }
        Ok(received)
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

/// Forwards what the agent does until its program ends, which ends the turn
/// it was in. What it returns closes then.
fn forward(channel: Arc<Mutex<Channel>>, output: Output, early: VecDeque<Event>, events: Sender<Event>) -> Receiver<()> {
    let (reading, ended) = mpsc::channel();
    thread::spawn(move || {
        let _reading: Sender<()> = reading;
        let send = |event| events.send(event).unwrap_or(());
        early.into_iter().for_each(send);
        for message in output {
            match channel.lock().expect("no one panics holding the channel").receive(&message) {
                Ok(received) => received.events.into_iter().for_each(send),
                Err(_) => break,
            }
        }
        if channel.lock().expect("no one panics holding the channel").in_turn {
            send(Event::TurnEnded(Outcome::Failed { cause: Cause::Other, message: "the agent program ended".into() }));
        }
    });
    ended
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use serde_json::json;

    use super::*;

    /// Opens at the first message, and adds nothing of its own.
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
        fn receive(&mut self, message: &Value) -> Received {
            match message.as_str() {
                Some("opened") => Received { opened: Some(Ok("the-session".into())), ..Received::default() },
                Some(text) => Event::Text { id: "1".into(), delta: text.into() }.into(),
                None => Received::default(),
            }
        }
    }

    fn open(script: &str, first: Option<&str>) -> (io::Result<Connection>, Receiver<Event>) {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        let (sender, events) = mpsc::channel();
        let connector = Connector { command_line: Vec::new(), protocol: Box::new(Bare), first: first.map(str::to_owned) };
        (connector.connect(command, sender), events)
    }

    #[test]
    fn a_program_that_ends_in_a_turn_fails_the_turn() {
        let (connection, events) = open(r#"read open; echo '"opened"'; read first; echo "$first"; echo not json; exit"#, Some("hello"));
        assert_eq!(connection.unwrap().session, "the-session");
        let events: Vec<_> = events.iter().collect();
        assert!(matches!(&events[..], [Event::Text { delta, .. }, Event::TurnEnded(Outcome::Failed { cause: Cause::Other, .. })] if delta == "hello"), "{events:?}");
    }

    #[test]
    fn a_program_that_ends_before_the_conversation_opens_is_an_error() {
        assert!(open("read open", None).0.is_err());
    }

    #[test]
    fn a_program_ends_with_its_connection_by_itself_or_not() {
        for script in ["read open; echo '\"opened\"'; cat > /dev/null", "read open; echo '\"opened\"'; exec sleep 60"] {
            let (connection, events) = open(script, None);
            drop(connection.unwrap());
            assert_eq!(events.recv_timeout(Duration::from_secs(1)), Err(mpsc::RecvTimeoutError::Disconnected));
        }
    }
}
