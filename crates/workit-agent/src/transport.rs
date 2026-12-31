use std::io::{self, BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

use serde_json::Value;

const EXIT_GRACE: Duration = Duration::from_secs(2);

pub(crate) struct Transport {
    program: Child,
    input: Option<ChildStdin>,
    ended: Receiver<()>,
}

impl Transport {
    pub fn start(mut command: Command) -> io::Result<(Transport, Receiver<Value>)> {
        let mut program = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let input = program.stdin.take();
        let output = BufReader::new(program.stdout.take().expect("its stdout is piped"));
        let (sender, messages) = mpsc::channel();
        let (reading, ended) = mpsc::channel();
        thread::spawn(move || {
            let _reading: Sender<()> = reading;
            let mut received = output.lines().map_while(Result::ok).filter_map(|line| serde_json::from_str(&line).ok());
            let _ = received.try_for_each(|message| sender.send(message));
        });
        Ok((Transport { program, input, ended }, messages))
    }

    pub fn send(&mut self, messages: &[Value]) -> io::Result<()> {
        let input = self.input.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        messages.iter().try_for_each(|message| writeln!(input, "{message}"))
    }
}

impl Drop for Transport {
    fn drop(&mut self) {
        self.input = None;
        let _ = self.ended.recv_timeout(EXIT_GRACE);
        let _ = self.program.kill();
        let _ = self.program.wait();
    }
}
