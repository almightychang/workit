//! The server process. Connections are read on a tokio runtime; the
//! `Workit` lives on the event loop thread, which takes their requests and
//! the ends of the server's own work from one inbox, one at a time. What
//! only reads or types into a sandbox's terminal goes to the terminal
//! straight from the connection, so a person interacting never waits behind
//! a request. Who asks is the server's to tell: the process at the other
//! end of the connection, and the sandbox it runs in, if any.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Instant;

use rustix::process::{Pid, Signal, kill_process};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::oneshot;
use workit_protocol::{Ask, Command, Mouse, Output, Reply, Request, decode, encode};

use workit_core::SandboxId;

use crate::sandbox::{Programs, Terminals};
use crate::{Ended, Error, Event, Workit};

/// Held by the running server, with its process id written in it.
const LOCK: &str = "server.lock";
/// Held by a server while it takes the home and binds its socket.
const STARTING: &str = "starting.lock";
/// Set, the server logs how long each event held its event loop.
const TRACE: &str = "WORKIT_TRACE";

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
    lock.lock()?;
    Ok(true)
}

/// Serves `home` until the process is killed; `run` carries out one command.
/// Only one server runs per home: a second one finds the lock taken. Once
/// its socket is bound it says so on stdout, and a client may connect while
/// it starts.
pub fn serve(
    home: PathBuf,
    programs: Programs,
    run: impl Run + Send + 'static,
) -> Result<(), Error> {
    std::fs::create_dir_all(workit_protocol::socket_folder(&home))?;
    let socket = workit_protocol::socket(&home);
    let (_lock, listener) = claim(&home, &socket)?;
    println!("workit server listens at {}", socket.display());

    let (started, start) = mpsc::channel();
    thread::spawn(move || event_loop(home, programs, run, started));
    let (inbox, terminals) = start.recv().expect("the event loop thread reports how it started")?;
    let build = workit_protocol::build()?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_io().build()?;
    runtime.block_on(async {
        listener.set_nonblocking(true)?;
        let listener = UnixListener::from_std(listener)?;
        loop {
            let (stream, _) = listener.accept().await?;
            let (inbox, terminals) = (inbox.clone(), terminals.clone());
            tokio::spawn(async move {
                if let Err(error) = answer(stream, inbox, terminals, build).await {
                    eprintln!("workit server: {error}");
                }
            });
        }
    })
}

/// Takes the home for this server and binds its socket, both while holding
/// the starting lock: a server that finds the home taken finds its socket
/// already bound.
fn claim(home: &Path, socket: &Path) -> Result<(File, std::os::unix::net::UnixListener), Error> {
    let starting = File::options().create(true).truncate(false).write(true).open(home.join(STARTING))?;
    starting.lock()?;
    let mut lock = File::options().create(true).truncate(false).write(true).open(home.join(LOCK))?;
    lock.try_lock().map_err(|_| Error::Running)?;
    lock.set_len(0)?;
    write!(lock, "{}", std::process::id())?;
    if socket.exists() {
        std::fs::remove_file(socket)?;
    }
    Ok((lock, std::os::unix::net::UnixListener::bind(socket)?))
}

/// Starts the `Workit`, hands its inbox to the connections, and takes one
/// event at a time for as long as the server runs.
fn event_loop(home: PathBuf, programs: Programs, mut run: impl Run, started: Sender<Result<(Sender<Event>, Terminals), Error>>) {
    let mut workit = match Workit::start(home, programs) {
        Ok(workit) => workit,
        Err(error) => return started.send(Err(error)).unwrap_or(()),
    };
    started.send(Ok((workit.inbox(), workit.terminals()))).unwrap_or(());
    let traced = std::env::var_os(TRACE).is_some();
    while let Some(event) = workit.next(None) {
        let (what, began) = (traced.then(|| what(&event)), Instant::now());
        match event {
            Event::Asked { peer, ask, reply } => {
                let caller = peer.and_then(|pid| workit.sandbox_of(pid));
                reply.send(answer_ask(&mut workit, &mut run, caller, ask)).unwrap_or(())
            }
            Event::Reported { sandbox, status } => {
                if let Err(error) = workit.reported(sandbox, status) {
                    eprintln!("workit server: {error}");
                }
            }
            Event::Seen(sandbox) => {
                if let Err(error) = workit.seen(&sandbox) {
                    eprintln!("workit server: {error}");
                }
            }
            Event::Ended(ended) => {
                if let Err(error) = workit.handle(ended) {
                    eprintln!("workit server: {error}");
                }
            }
        }
        if let Some(what) = what {
            eprintln!("workit server: {} {what} took {:.1?}", jiff::Timestamp::now(), began.elapsed());
        }
    }
}

/// What an event is, for the trace: a command by its name alone, since its
/// arguments may hold a ticket's text.
fn what(event: &Event) -> String {
    match event {
        Event::Asked { ask: Ask::Run(command), .. } => format!("run {}", command.args.first().map_or("", String::as_str)),
        Event::Asked { ask, .. } => ask.name().into(),
        Event::Reported { .. } => "reported".into(),
        Event::Seen(_) => "seen".into(),
        Event::Ended(Ended::Program(_)) => "program ended".into(),
        Event::Ended(Ended::Deleted(_)) => "deleted".into(),
        Event::Ended(Ended::Looked(_)) => "looked at forges".into(),
    }
}

/// Answers one request; a command line is the CLI's to run.
fn answer_ask(workit: &mut Workit, run: &mut impl Run, caller: Option<SandboxId>, ask: Ask) -> Reply {
    let replied = match ask {
        Ask::Run(command) => return Reply::Output(run(workit, caller, command)),
        Ask::Overview => workit.overview().map(Reply::Overview),
        Ask::Launch { agent } => workit.launch(agent.as_str().into()).map(opened),
        Ask::Stop { agent } => workit.stop(agent.as_str().into()).map(|()| Reply::Done),
        Ask::Release { work } => workit.release(work.as_str().into()).map(|()| Reply::Done),
        Ask::Dismiss { work } => workit.dismiss(work.as_str().into()).map(|()| Reply::Done),
        Ask::OpenShell { work } => workit.open_shell(work.as_str().into()).map(opened),
        Ask::Ticket { work } => workit.ticket(&work.as_str().into()).map(Reply::Ticket),
        Ask::Peek { sandbox } => workit.peek(&sandbox.as_str().into()).map(Reply::Screen),
        Ask::Screen { sandbox, cols, rows } => workit.screen(&sandbox.as_str().into(), cols, rows).map(Reply::Screen),
        Ask::Input { sandbox, bytes } => workit.input(&sandbox.as_str().into(), bytes).map(|()| Reply::Done),
        Ask::Mouse { sandbox, mouse } => workit.mouse(&sandbox.as_str().into(), mouse).map(|()| Reply::Done),
    };
    replied.unwrap_or_else(|error| Reply::Refused(error.to_string()))
}

fn opened(sandbox: SandboxId) -> Reply {
    Reply::Opened { sandbox: sandbox.to_string() }
}

/// Answers the connection's requests until the client closes it.
async fn answer(mut stream: UnixStream, inbox: Sender<Event>, terminals: Terminals, build: u64) -> io::Result<()> {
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
            match at_terminal(&terminals, &inbox, request.ask).await {
                Ok(reply) => reply,
                Err(ask) => {
                    let (reply, replied) = oneshot::channel();
                    let stopped = || io::Error::other("the server stopped");
                    inbox.send(Event::Asked { peer, ask, reply }).map_err(|_| stopped())?;
                    replied.await.map_err(|_| stopped())?
                }
            }
        } else {
            Reply::Refused("the server runs another build of workit; run `workit server stop` and try again".into())
        };
        stream.write_all(&encode(&reply)).await?;
    }
}

/// What a request asks of a sandbox's terminal alone.
enum Reach {
    Screen { cols: u16, rows: u16 },
    Peek,
    Input(Vec<u8>),
    Mouse(Mouse),
}

/// Answers what only reads or types into a sandbox's terminal, off the
/// event loop thread; any other request is handed back. A screen shown is
/// told to the event loop afterwards, so its Work's wait counts as seen.
async fn at_terminal(terminals: &Terminals, inbox: &Sender<Event>, ask: Ask) -> Result<Reply, Ask> {
    let (sandbox, reach) = match ask {
        Ask::Screen { sandbox, cols, rows } => (sandbox, Reach::Screen { cols, rows }),
        Ask::Peek { sandbox } => (sandbox, Reach::Peek),
        Ask::Input { sandbox, bytes } => (sandbox, Reach::Input(bytes)),
        Ask::Mouse { sandbox, mouse } => (sandbox, Reach::Mouse(mouse)),
        ask => return Err(ask),
    };
    let sandbox = SandboxId::from(sandbox.as_str());
    let Some(terminal) = terminals.lock().unwrap().get(&sandbox).cloned() else {
        return Ok(Reply::Refused(format!("sandbox {sandbox} is not open")));
    };
    let inbox = inbox.clone();
    let reached = tokio::task::spawn_blocking(move || match reach {
        Reach::Screen { cols, rows } => {
            terminal.resize(cols, rows);
            let frame = terminal.frame()?;
            inbox.send(Event::Seen(sandbox)).unwrap_or(());
            Ok(Reply::Screen(frame))
        }
        Reach::Peek => terminal.peek().map(Reply::Screen),
        Reach::Input(bytes) => {
            terminal.input(bytes);
            Ok(Reply::Done)
        }
        Reach::Mouse(mouse) => {
            terminal.mouse(mouse);
            Ok(Reply::Done)
        }
    });
    let replied: Result<Reply, Error> = reached.await.unwrap_or_else(|error| Err(io::Error::other(error).into()));
    Ok(replied.unwrap_or_else(|error| Reply::Refused(error.to_string())))
}
