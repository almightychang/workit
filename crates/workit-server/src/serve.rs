//! The server process. Connections are answered on a tokio runtime; the
//! `Workit` lives on one owner thread, which runs their commands one at a
//! time and closes sandboxes whose programs ended in between.

use std::fs::File;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::oneshot;
use workit_protocol::{Command, Output, SOCKET, VERSION, decode, encode};

use crate::sandbox::Programs;
use crate::{Error, Workit};

/// How long an ended sandbox may wait to be closed while no command comes.
const EXITS_EVERY: Duration = Duration::from_millis(100);

type Job = (Command, oneshot::Sender<Output>);

/// Serves `home` until the process is killed; `run` carries out one command.
/// Only one server runs per home: a second one finds the lock taken.
pub fn serve(
    home: PathBuf,
    programs: Programs,
    run: impl FnMut(&mut Workit, Command) -> Output + Send + 'static,
) -> Result<(), Error> {
    std::fs::create_dir_all(&home)?;
    let lock = File::create(home.join("server.lock"))?;
    lock.try_lock().map_err(|_| Error::Running)?;
    let socket = home.join(SOCKET);
    let (jobs, queue) = mpsc::channel();
    let (started, start) = mpsc::channel();
    thread::spawn(move || own(home, programs, queue, run, started));
    start.recv().expect("the owner reports how it started")?;

    if socket.exists() {
        std::fs::remove_file(&socket)?;
    }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_io().build()?;
    runtime.block_on(async {
        let listener = UnixListener::bind(&socket)?;
        loop {
            let (stream, _) = listener.accept().await?;
            let jobs = jobs.clone();
            tokio::spawn(async move {
                if let Err(error) = answer(stream, jobs).await {
                    eprintln!("workit server: {error}");
                }
            });
        }
    })
}

fn own(
    home: PathBuf,
    programs: Programs,
    queue: Receiver<Job>,
    mut run: impl FnMut(&mut Workit, Command) -> Output,
    started: Sender<Result<(), Error>>,
) {
    let mut workit = match Workit::start(home, programs) {
        Ok(workit) => workit,
        Err(error) => return started.send(Err(error)).unwrap_or(()),
    };
    started.send(Ok(())).unwrap_or(());
    loop {
        match queue.recv_timeout(EXITS_EVERY) {
            Ok((command, reply)) => reply.send(run(&mut workit, command)).unwrap_or(()),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        loop {
            match workit.close_exited(Duration::ZERO) {
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(error) => eprintln!("workit server: closing an ended sandbox: {error}"),
            }
        }
    }
}

async fn answer(mut stream: UnixStream, jobs: Sender<Job>) -> io::Result<()> {
    let mut body = vec![0; stream.read_u32_le().await? as usize];
    stream.read_exact(&mut body).await?;
    let command: Command = decode(&body)?;
    let output = if command.version == VERSION {
        let (reply, output) = oneshot::channel();
        let stopped = || io::Error::other("the server stopped");
        jobs.send((command, reply)).map_err(|_| stopped())?;
        output.await.map_err(|_| stopped())?
    } else {
        let stderr = format!("the server runs workit {VERSION}, this is {}; end the server and try again\n", command.version);
        Output { stderr: stderr.into_bytes(), code: 1, ..Output::default() }
    };
    stream.write_all(&encode(&output)).await
}
