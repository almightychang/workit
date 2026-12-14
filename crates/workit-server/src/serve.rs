//! The server process. Connections are answered on a tokio runtime; the
//! `Workit` lives on one owner thread, which answers their requests one at a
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
use workit_protocol::{Ask, Command, Output, Reply, Request, SOCKET, VERSION, decode, encode};

use workit_core::SandboxId;

use crate::sandbox::Programs;
use crate::{Error, Workit};

/// How long an ended sandbox may wait to be closed while no command comes.
const EXITS_EVERY: Duration = Duration::from_millis(100);

type Job = (Ask, oneshot::Sender<Reply>);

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
            Ok((ask, reply)) => reply.send(answer_ask(&mut workit, &mut run, ask)).unwrap_or(()),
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

/// Answers one request; a command line is the CLI's to run.
fn answer_ask(workit: &mut Workit, run: &mut impl FnMut(&mut Workit, Command) -> Output, ask: Ask) -> Reply {
    let replied = match ask {
        Ask::Run(command) => return Reply::Output(run(workit, command)),
        Ask::Overview => workit.overview().map(Reply::Overview),
        Ask::Launch { work } => collect_garbage(workit).and_then(|()| workit.launch(work.as_str().into())).map(opened),
        Ask::Neighbors { work } => workit.neighbors(&work.as_str().into()).map(Reply::Neighbors),
        Ask::Stop { work } => workit.stop(work.as_str().into()).map(|()| Reply::Done),
        Ask::Screen { sandbox, cols, rows } => workit.screen(&sandbox.as_str().into(), cols, rows).map(Reply::Screen),
        Ask::Input { sandbox, bytes } => workit.input(&sandbox.as_str().into(), bytes).map(|()| Reply::Done),
    };
    replied.unwrap_or_else(|error| Reply::Refused(error.to_string()))
}

fn opened(sandbox: SandboxId) -> Reply {
    Reply::Opened { sandbox: sandbox.to_string() }
}

/// Clears stale folders before a request may make a workspace, logging those
/// it could not remove.
fn collect_garbage(workit: &Workit) -> Result<(), Error> {
    for (folder, error) in workit.collect_garbage()? {
        eprintln!("workit server: could not remove {folder}: {error}");
    }
    Ok(())
}

/// Answers the connection's requests until the client closes it.
async fn answer(mut stream: UnixStream, jobs: Sender<Job>) -> io::Result<()> {
    loop {
        let length = match stream.read_u32_le().await {
            Ok(length) => length,
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(error),
        };
        let mut body = vec![0; length as usize];
        stream.read_exact(&mut body).await?;
        let request: Request = decode(&body)?;
        let reply = if request.version == VERSION {
            let (reply, replied) = oneshot::channel();
            let stopped = || io::Error::other("the server stopped");
            jobs.send((request.ask, reply)).map_err(|_| stopped())?;
            replied.await.map_err(|_| stopped())?
        } else {
            let version = request.version;
            Reply::Refused(format!("the server runs workit {VERSION}, this is {version}; end the server and try again"))
        };
        stream.write_all(&encode(&reply)).await?;
    }
}
