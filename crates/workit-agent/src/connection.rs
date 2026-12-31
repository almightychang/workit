use std::io::{self, BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::Value;
use workit_core::SessionId;

const EXIT_GRACE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Text { id: String, delta: String },
    Tool { id: String, title: String, state: Progress },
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    SignedOut,
    LimitReached,
    Other,
}

pub(crate) trait Protocol: Send {
    fn open(&mut self) -> Vec<Value>;
    fn send(&mut self, text: &str) -> Vec<Value>;
    fn answer(&mut self, question: &str, allow: bool) -> Vec<Value>;
    fn interrupt(&mut self) -> Vec<Value>;
    fn receive(&mut self, message: &Value) -> Vec<Effect>;
}

pub(crate) enum Effect {
    Opened(Result<SessionId, String>),
    Emit(Event),
    Send(Value),
}

pub struct Connector {
    pub command_line: Vec<String>,
    pub(crate) protocol: Box<dyn Protocol>,
    pub(crate) first: Option<String>,
}

impl Connector {
    pub fn connect(self, mut command: Command, events: Sender<Event>) -> io::Result<Connection> {
        let mut program = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let input = program.stdin.take().expect("its stdin is piped");
        let mut output = Output::new(program.stdout.take().expect("its stdout is piped"));
        let mut client = Client { protocol: self.protocol, input: Some(input), in_turn: false };
        let mut connection = match client.open(&mut output) {
            Ok((session, early)) => {
                let client = Arc::new(Mutex::new(client));
                let ended = forward(Arc::clone(&client), output, early, events);
                Connection { session, client, ended, program }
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

pub struct Connection {
    pub session: SessionId,
    client: Arc<Mutex<Client>>,
    ended: Receiver<()>,
    program: Child,
}

impl Connection {
    pub fn send(&mut self, text: &str) -> io::Result<()> {
        let mut client = self.client();
        client.in_turn = true;
        let messages = client.protocol.send(text);
        client.write(messages)
    }

    pub fn answer(&mut self, question: &str, allow: bool) -> io::Result<()> {
        let mut client = self.client();
        let messages = client.protocol.answer(question, allow);
        client.write(messages)
    }

    pub fn interrupt(&mut self) -> io::Result<()> {
        let mut client = self.client();
        let messages = client.protocol.interrupt();
        client.write(messages)
    }

    fn client(&self) -> std::sync::MutexGuard<'_, Client> {
        self.client.lock().expect("no one panics holding the client")
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.client().input = None;
        let _ = self.ended.recv_timeout(EXIT_GRACE);
        end(&mut self.program);
    }
}

pub(crate) fn end(program: &mut Child) {
    let _ = program.kill();
    let _ = program.wait();
}

struct Client {
    protocol: Box<dyn Protocol>,
    input: Option<ChildStdin>,
    in_turn: bool,
}

impl Client {
    fn open(&mut self, output: &mut Output) -> io::Result<(SessionId, Vec<Event>)> {
        let messages = self.protocol.open();
        self.write(messages)?;
        let mut early = Vec::new();
        for message in output {
            match self.receive(&message, |event| early.push(event))? {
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

    fn receive(&mut self, message: &Value, mut emit: impl FnMut(Event)) -> io::Result<Option<Result<SessionId, String>>> {
        let mut opened = None;
        for effect in self.protocol.receive(message) {
            match effect {
                Effect::Opened(result) => opened = Some(result),
                Effect::Send(reply) => self.write(vec![reply])?,
                Effect::Emit(event) => {
                    self.in_turn &= !matches!(event, Event::TurnEnded(_));
                    emit(event);
                }
            }
        }
        Ok(opened)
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

pub(crate) struct Output {
    lines: io::Lines<BufReader<ChildStdout>>,
}

impl Output {
    pub fn new(stdout: ChildStdout) -> Output {
        Output { lines: BufReader::new(stdout).lines() }
    }
}

impl Iterator for Output {
    type Item = Value;

    fn next(&mut self) -> Option<Value> {
        self.lines.by_ref().map_while(Result::ok).find_map(|line| serde_json::from_str(&line).ok())
    }
}

fn forward(client: Arc<Mutex<Client>>, output: Output, early: Vec<Event>, events: Sender<Event>) -> Receiver<()> {
    let (reading, ended) = mpsc::channel();
    thread::spawn(move || {
        let _reading: Sender<()> = reading;
        let send = |event| events.send(event).unwrap_or(());
        early.into_iter().for_each(send);
        for message in output {
            if client.lock().expect("no one panics holding the client").receive(&message, send).is_err() {
                break;
            }
        }
        if client.lock().expect("no one panics holding the client").in_turn {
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
        fn receive(&mut self, message: &Value) -> Vec<Effect> {
            match message.as_str() {
                Some("opened") => vec![Effect::Opened(Ok("the-session".into()))],
                Some(text) => vec![Effect::Emit(Event::Text { id: "1".into(), delta: text.into() })],
                None => Vec::new(),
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
