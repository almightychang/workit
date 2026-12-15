//! The server process. Connections are answered on a tokio runtime; the
//! `Workit` lives on one owner thread, which answers their requests one at a
//! time and closes sandboxes whose programs ended in between. Who asks is the
//! server's to tell: the process at the other end of the connection, and the
//! sandbox it runs in, if any.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::oneshot;
use workit_protocol::{Ask, Command, Output, Reply, Request, decode, encode};

use workit_core::SandboxId;

use crate::sandbox::Programs;
use crate::{Error, Workit};

/// Held by the running server, with its process id written in it.
const LOCK: &str = "server.lock";
/// How long `stop` waits for the server to end.
const STOPPING: Duration = Duration::from_secs(10);

/// How long an ended sandbox may wait to be closed while no command comes.
const EXITS_EVERY: Duration = Duration::from_millis(100);

/// A request, with the process that sent it.
type Job = (Option<u32>, Ask, oneshot::Sender<Reply>);

/// Carries out a command line for the sandbox it comes from, none for a person.
pub trait Run: FnMut(&mut Workit, Option<SandboxId>, Command) -> Output {}
impl<F: FnMut(&mut Workit, Option<SandboxId>, Command) -> Output> Run for F {}

/// Ends the server serving `home`, if one runs, and waits until it has.
/// Its agents run again when the next server starts. Returns whether one ran.
pub fn stop(home: &Path) -> Result<bool, Error> {
    let Ok(lock) = File::open(home.join(LOCK)) else { return Ok(false) };
    if lock.try_lock().is_ok() {
        return Ok(false);
    }
    let pid = std::fs::read_to_string(home.join(LOCK))?;
    let pid = pid.trim().parse().ok().and_then(Pid::from_raw).ok_or_else(|| io::Error::other(format!("{LOCK} holds no process id")))?;
    kill_process(pid, Signal::TERM).map_err(io::Error::from)?;
    let deadline = Instant::now() + STOPPING;
    while lock.try_lock().is_err() {
        if Instant::now() > deadline {
            return Err(io::Error::other(format!("the server, process {pid}, did not end")).into());
        }
        thread::sleep(Duration::from_millis(20));
    }
    Ok(true)
}

/// Serves `home` until the process is killed; `run` carries out one command.
/// Only one server runs per home: a second one finds the lock taken.
pub fn serve(
    home: PathBuf,
    programs: Programs,
    run: impl Run + Send + 'static,
) -> Result<(), Error> {
    std::fs::create_dir_all(&home)?;
    let mut lock = File::options().create(true).truncate(false).write(true).open(home.join(LOCK))?;
    lock.try_lock().map_err(|_| Error::Running)?;
    lock.set_len(0)?;
    write!(lock, "{}", std::process::id())?;
    let socket = workit_protocol::socket(&home);
    let (jobs, queue) = mpsc::channel();
    let (started, start) = mpsc::channel();
    thread::spawn(move || own(home, programs, queue, run, started));
    start.recv().expect("the owner reports how it started")?;

    if socket.exists() {
        std::fs::remove_file(&socket)?;
    }
    let build = workit_protocol::build()?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_io().build()?;
    runtime.block_on(async {
        let listener = UnixListener::bind(&socket)?;
        loop {
            let (stream, _) = listener.accept().await?;
            let jobs = jobs.clone();
            tokio::spawn(async move {
                if let Err(error) = answer(stream, jobs, build).await {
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
    mut run: impl Run,
    started: Sender<Result<(), Error>>,
) {
    let mut workit = match Workit::start(home, programs) {
        Ok(workit) => workit,
        Err(error) => return started.send(Err(error)).unwrap_or(()),
    };
    started.send(Ok(())).unwrap_or(());
    loop {
        match queue.recv_timeout(EXITS_EVERY) {
            Ok((peer, ask, reply)) => {
                let caller = peer.and_then(|pid| workit.sandbox_of(pid));
                reply.send(answer_ask(&mut workit, &mut run, caller, ask)).unwrap_or(())
            }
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
fn answer_ask(workit: &mut Workit, run: &mut impl Run, caller: Option<SandboxId>, ask: Ask) -> Reply {
    let replied = match ask {
        Ask::Run(command) => return Reply::Output(run(workit, caller, command)),
        Ask::Overview => workit.overview().map(Reply::Overview),
        Ask::Launch { agent } => collect_garbage(workit).and_then(|()| workit.launch(agent.as_str().into())).map(opened),
        Ask::Stop { agent } => workit.stop(agent.as_str().into()).map(|()| Reply::Done),
        Ask::OpenShell { work } => collect_garbage(workit).and_then(|()| workit.open_shell(work.as_str().into())).map(opened),
        Ask::Screen { sandbox, cols, rows } => workit.screen(&sandbox.as_str().into(), cols, rows).map(Reply::Screen),
        Ask::Input { sandbox, bytes } => workit.input(&sandbox.as_str().into(), bytes).map(|()| Reply::Done),
        Ask::Mouse { sandbox, mouse } => workit.mouse(&sandbox.as_str().into(), mouse).map(|()| Reply::Done),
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
async fn answer(mut stream: UnixStream, jobs: Sender<Job>, build: u64) -> io::Result<()> {
    let peer = stream.peer_cred()?.pid().and_then(|pid| u32::try_from(pid).ok());
    loop {
        let length = match stream.read_u32_le().await {
            Ok(length) => length,
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(error),
        };
        let mut body = vec![0; length as usize];
        stream.read_exact(&mut body).await?;
        let request: Request = decode(&body)?;
        let reply = if request.build == build {
            let (reply, replied) = oneshot::channel();
            let stopped = || io::Error::other("the server stopped");
            jobs.send((peer, request.ask, reply)).map_err(|_| stopped())?;
            replied.await.map_err(|_| stopped())?
        } else {
            Reply::Refused("the server runs another build of workit; run `workit server stop` and try again".into())
        };
        stream.write_all(&encode(&reply)).await?;
    }
}
