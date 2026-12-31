use std::io;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::transport::Transport;

const PATIENCE: Duration = Duration::from_secs(30);

pub(crate) struct Exchange {
    transport: Transport,
    messages: Receiver<Value>,
    deadline: Instant,
}

impl Exchange {
    pub fn start(command: Command) -> io::Result<Exchange> {
        Exchange::start_within(PATIENCE, command)
    }

    fn start_within(patience: Duration, mut command: Command) -> io::Result<Exchange> {
        command.stderr(Stdio::null());
        let (transport, messages) = Transport::start(command)?;
        Ok(Exchange { transport, messages, deadline: Instant::now() + patience })
    }

    pub fn ask<T>(&mut self, messages: &[Value], answer: impl Fn(&Value) -> Option<T>) -> io::Result<T> {
        self.transport.send(messages)?;
        loop {
            let message = self.messages.recv_timeout(self.deadline.saturating_duration_since(Instant::now())).map_err(|error| match error {
                RecvTimeoutError::Timeout => io::Error::from(io::ErrorKind::TimedOut),
                RecvTimeoutError::Disconnected => io::Error::other("the program ended before it answered"),
            })?;
            if let Some(found) = answer(&message) {
                return Ok(found);
            }
        }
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
        exchange.ask(&[json!({"id": 1})], |message| message.get("answer").cloned())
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
