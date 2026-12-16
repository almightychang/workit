//! The client side of every command: send the command line to the server,
//! starting one if none answers, and print what it answers.

use std::env;
use std::fs::File;
use std::io::{self, BufRead, BufReader, IsTerminal, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::fs::FileTypeExt;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use workit_protocol::{Ask, Reply, Request, decode, encode, receive, send};

pub fn run(home: &Path, args: Vec<String>) -> io::Result<u8> {
    let command = workit_protocol::Command { args, dir: env::current_dir()?, stdin: piped()? };
    let mut server = Server::connect(home, env::var_os("WORKIT_SANDBOX").is_some())?;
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

    pub fn build(&self) -> u64 {
        self.build
    }
}

/// A connection of the TUI's own, asked without blocking its loop. The
/// server is up already: the TUI's first connection started it.
pub struct Link {
    stream: tokio::net::UnixStream,
    build: u64,
}

impl Link {
    pub async fn connect(home: &Path, build: u64) -> io::Result<Link> {
        Ok(Link { stream: tokio::net::UnixStream::connect(workit_protocol::socket(home)).await?, build })
    }

    pub async fn ask(&mut self, ask: Ask) -> io::Result<Reply> {
        self.stream.write_all(&encode(&Request { build: self.build, ask })).await?;
        let mut length = [0; 4];
        self.stream.read_exact(&mut length).await?;
        let mut body = vec![0; u32::from_le_bytes(length) as usize];
        self.stream.read_exact(&mut body).await?;
        decode(&body)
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
    let log = home.join("server.log");
    let mut server = Command::new(env::current_exe()?)
        .arg("server")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(File::options().create(true).append(true).open(&log)?)
        .process_group(0)
        .spawn()?;
    let listening = server.stdout.take().expect("the server's stdout is piped");
    if BufReader::new(listening).read_line(&mut String::new())? == 0 {
        let _ = server.wait();
        let logged = std::fs::read_to_string(&log)?;
        let why = logged.rsplit_once(" workit server: ").map_or("", |(_, why)| why.trim_end());
        return Err(io::Error::other(format!("the server did not start: {why}\nsee {}", log.display())));
    }
    UnixStream::connect(&socket).map_err(|error| io::Error::new(error.kind(), format!("no server started; see {}", log.display())))
}
