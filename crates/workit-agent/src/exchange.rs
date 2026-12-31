use std::io::{self, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::connection::{Output, end};

const PATIENCE: Duration = Duration::from_secs(30);

pub(crate) struct Exchange {
    program: Child,
    input: ChildStdin,
    messages: Receiver<Value>,
    deadline: Instant,
}

impl Exchange {
    pub fn start(command: Command) -> io::Result<Exchange> {
        Exchange::start_within(PATIENCE, command)
    }

    fn start_within(patience: Duration, mut command: Command) -> io::Result<Exchange> {
        let mut program = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let input = program.stdin.take().expect("its stdin is piped");
        let mut output = Output::new(program.stdout.take().expect("its stdout is piped"));
        let (sender, messages) = mpsc::channel();
        thread::spawn(move || output.try_for_each(|message| sender.send(message)));
        Ok(Exchange { program, input, messages, deadline: Instant::now() + patience })
    }

    pub fn send(&mut self, message: &Value) -> io::Result<()> {
        writeln!(self.input, "{message}")
    }

    pub fn find<T>(&self, wanted: impl Fn(&Value) -> Option<T>) -> io::Result<T> {
        loop {
            let message = self.messages.recv_timeout(self.deadline.saturating_duration_since(Instant::now())).map_err(|error| match error {
                RecvTimeoutError::Timeout => io::Error::from(io::ErrorKind::TimedOut),
                RecvTimeoutError::Disconnected => io::Error::other("the program ended before it answered"),
            })?;
            if let Some(found) = wanted(&message) {
                return Ok(found);
            }
        }
    }
}

impl Drop for Exchange {
    fn drop(&mut self) {
        end(&mut self.program);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn ask(script: &str, patience: Duration) -> io::Result<Value> {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        let mut exchange = Exchange::start_within(patience, command)?;
        exchange.send(&json!({"id": 1}))?;
        exchange.find(|message| message.get("answer").cloned())
    }

    #[test]
    fn the_answer_is_found_past_what_else_the_program_writes() {
        let script = r#"read asked; echo not json; echo '{"news":1}'; echo "{\"answer\":$asked}"; exec sleep 60"#;
        assert_eq!(ask(script, PATIENCE).unwrap(), json!({"id": 1}));
    }

    #[test]
    fn a_program_that_ends_or_never_answers_is_an_error() {
        assert_eq!(ask("read asked", PATIENCE).unwrap_err().kind(), io::ErrorKind::Other);
        assert_eq!(ask("exec sleep 60", Duration::from_millis(100)).unwrap_err().kind(), io::ErrorKind::TimedOut);
    }
}
