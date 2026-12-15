//! The client side of every command: send the command line to the server,
//! starting one if none answers, and print what it answers.

use std::env;
use std::fs::File;
use std::io::{self, IsTerminal, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use workit_protocol::{Ask, Reply, Request, receive, send};

const STARTING: Duration = Duration::from_secs(5);

pub fn run(home: &Path, args: Vec<String>) -> io::Result<u8> {
    let command = workit_protocol::Command {
        args,
        dir: env::current_dir()?,
        stdin: piped()?,
        sandbox: env::var("WORKIT_SANDBOX").ok(),
    };
    let mut server = Server::connect(home, command.sandbox.is_some())?;
    match server.ask(Ask::Run(command))? {
        Reply::Output(output) => {
            io::stdout().write_all(&output.stdout)?;
            io::stderr().write_all(&output.stderr)?;
            Ok(output.code)
        }
        Reply::Refused(reason) => {
            eprintln!("workit: {reason}");
            Ok(1)
        }
        other => Err(unexpected(other)),
    }
}

/// What a pipe or a file on stdin holds; a terminal or `/dev/null` gives
/// nothing.
fn piped() -> io::Result<Option<Vec<u8>>> {
    let stdin = io::stdin();
    let kind = File::from(stdin.as_fd().try_clone_to_owned()?).metadata()?.file_type();
    if stdin.is_terminal() || !(kind.is_fifo() || kind.is_file()) {
        return Ok(None);
    }
    let mut text = Vec::new();
    stdin.lock().read_to_end(&mut text)?;
    Ok(Some(text))
}

/// Starts the server when none answers, but never from inside a sandbox:
/// its home there need not be the server's, and a second server would
/// collect the Work's workspace as garbage.
/// A connection to the server, starting one outside a sandbox if none
/// answers.
pub struct Server {
    stream: UnixStream,
    build: u64,
}

impl Server {
    pub fn connect(home: &Path, in_sandbox: bool) -> io::Result<Server> {
        Ok(Server { stream: connect(home, in_sandbox)?, build: workit_protocol::build()? })
    }

    pub fn ask(&mut self, ask: Ask) -> io::Result<Reply> {
        send(&mut self.stream, &Request { build: self.build, ask })?;
        receive(&mut self.stream)
    }
}

pub fn unexpected(reply: Reply) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("the server answered {reply:?}"))
}

fn connect(home: &Path, in_sandbox: bool) -> io::Result<UnixStream> {
    let socket = workit_protocol::socket(home);
    match UnixStream::connect(&socket) {
        Ok(server) => return Ok(server),
        Err(error) if in_sandbox => {
            let outside = format!("no server answers at {}; the server runs outside the sandbox", socket.display());
            return Err(io::Error::new(error.kind(), outside));
        }
        Err(_) => {}
    }
    std::fs::create_dir_all(home)?;
    Command::new(env::current_exe()?)
        .arg("server")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(File::options().create(true).append(true).open(home.join("server.log"))?)
        .process_group(0)
        .spawn()?;
    let deadline = Instant::now() + STARTING;
    loop {
        match UnixStream::connect(&socket) {
            Ok(server) => return Ok(server),
            Err(error) if Instant::now() > deadline => return Err(error),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}
