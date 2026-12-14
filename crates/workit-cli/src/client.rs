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

use workit_protocol::{Output, SOCKET, VERSION, receive, send};

const STARTING: Duration = Duration::from_secs(5);

pub fn run(home: &Path, args: Vec<String>) -> io::Result<u8> {
    let command = workit_protocol::Command {
        version: VERSION.into(),
        args,
        dir: env::current_dir()?,
        stdin: piped()?,
        sandbox: env::var("WORKIT_SANDBOX").ok(),
    };
    let mut server = connect(home)?;
    send(&mut server, &command)?;
    let output: Output = receive(&mut server)?;
    io::stdout().write_all(&output.stdout)?;
    io::stderr().write_all(&output.stderr)?;
    Ok(output.code)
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

fn connect(home: &Path) -> io::Result<UnixStream> {
    let socket = home.join(SOCKET);
    if let Ok(server) = UnixStream::connect(&socket) {
        return Ok(server);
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
