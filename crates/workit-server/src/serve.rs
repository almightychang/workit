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
use workit_protocol::{Ask, Input, Reply, Request, decode, encode};

use workit_core::document::Reference;
use workit_core::{Actor, SandboxId};

use crate::sandbox::{Programs, Terminals};
use crate::{Ended, Error, Event, Workit, doctor};

/// Held by the running server, with its process id written in it.
const LOCK: &str = "server.lock";
/// Held by a server while it takes the home and binds its socket.
const STARTING: &str = "starting.lock";
/// Set, the server logs how long each event held its event loop.
const TRACE: &str = "WORKIT_TRACE";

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

/// Serves `home` until the process is killed.
/// Only one server runs per home: a second one finds the lock taken. A
/// client may connect once its socket is bound; it says so on stdout once
/// it has started and serves, and ends without a word if it cannot.
pub fn serve(home: PathBuf, programs: Programs) -> Result<(), Error> {
    std::fs::create_dir_all(workit_protocol::socket_folder(&home))?;
    let socket = workit_protocol::socket(&home);
    let (_lock, listener) = claim(&home, &socket)?;

    let (started, start) = mpsc::channel();
    thread::spawn(move || event_loop(home, programs, started));
    let (inbox, terminals) = start.recv().expect("the event loop thread reports how it started")?;
    println!("workit server listens at {}", socket.display());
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
                    crate::log!("{error}");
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
fn event_loop(home: PathBuf, programs: Programs, started: Sender<Result<(Sender<Event>, Terminals), Error>>) {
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
                reply.send(answer_ask(&mut workit, caller, ask)).unwrap_or(())
            }
            Event::TurnEnded(sandbox) => {
                if let Err(error) = workit.turn_ended(sandbox) {
                    crate::log!("{error}");
                }
            }
            Event::Seen(sandbox) => {
                if let Err(error) = workit.attend(&sandbox) {
                    crate::log!("{error}");
                }
            }
            Event::Ended(ended) => {
                if let Err(error) = workit.handle(ended) {
                    crate::log!("{error}");
                }
            }
        }
        if let Some(what) = what {
            crate::log!("{what} took {:.1?}", began.elapsed());
        }
    }
}

/// What an event is, for the trace: a request by its name alone, since what
/// it carries may be a Work's brief.
fn what(event: &Event) -> String {
    match event {
        Event::Asked { ask, .. } => <&str>::from(ask).into(),
        Event::TurnEnded(_) => "turn ended".into(),
        Event::Seen(_) => "seen".into(),
        Event::Ended(Ended::Program(_)) => "program ended".into(),
        Event::Ended(Ended::Deleted(_)) => "deleted".into(),
        Event::Ended(Ended::Looked(_)) => "looked at forges".into(),
    }
}

/// Answers one request, from inside the sandbox `caller` or outside all.
fn answer_ask(workit: &mut Workit, caller: Option<SandboxId>, ask: Ask) -> Reply {
    try_answer(workit, caller, ask).unwrap_or_else(|error| Reply::Refused(error.to_string()))
}

fn try_answer(workit: &mut Workit, caller: Option<SandboxId>, ask: Ask) -> Result<Reply, Error> {
    let done = |()| Reply::Done;
    match ask {
        Ask::Projects => workit.projects().map(Reply::Projects),
        Ask::AddProject(project) => workit.add_project(&project.name, &project.url).map(done),
        Ask::New { title, project } => workit.create(title, &project).map(|id| Reply::Created(id.to_string())),
        Ask::Works => workit.works().map(Reply::Works),
        Ask::Show { work, at } => workit.show(&work.as_str().into(), at).map(|work| Reply::Work(Box::new(work))),
        Ask::Revisions { work } => workit.revisions(&work.as_str().into()).map(Reply::Revisions),
        Ask::Neighbors { work } => workit.neighbors(&work.as_str().into()).map(Reply::Neighbors),
        Ask::Overview => workit.overview().map(Reply::Overview),
        Ask::Search { query } => workit.search(&query).map(Reply::Found),
        Ask::Edit { work, edit } => workit.edit(actor(caller), work.as_str().into(), *edit).map(done),
        Ask::Watch { work, url } => workit.watch(work.as_str().into(), &url).map(|thread| Reply::Watching(thread.to_string())),
        Ask::Unwatch { work, url } => workit.unwatch(work.as_str().into(), &url).map(done),
        Ask::Changes { work } => workit.changed(&work.as_str().into()).map(Reply::Changes),
        Ask::Document { work, name } => workit.document(&reference(&work, &name)?).map(Reply::Document),
        Ask::WriteDocument { work, name, text } => workit.write_document(actor(caller), reference(&work, &name)?, text).map(done),
        Ask::DeleteDocument { work, name } => workit.delete_document(actor(caller), reference(&work, &name)?).map(done),
        Ask::Me => workit.place(caller).map(Reply::Place),
        Ask::Doctor => Ok(Reply::Needs(doctor::examine())),
        Ask::Poke { sandbox, message } => workit.pass_on(caller, &sandbox.as_str().into(), &message).map(done),
        Ask::Launch { agent } => workit.launch(agent.as_str().into()).map(opened),
        Ask::Stop { agent } => workit.stop(agent.as_str().into()).map(done),
        Ask::Release { work } => workit.release(work.as_str().into()).map(done),
        Ask::Dismiss { work } => workit.dismiss(work.as_str().into()).map(done),
        Ask::OpenShell { work } => workit.open_shell(work.as_str().into()).map(opened),
        Ask::Brief { work } => workit.brief(&work.as_str().into()).map(Reply::Brief),
        Ask::Peek { sandbox } => workit.peek(&sandbox.as_str().into()).map(Reply::Screen),
        Ask::Screen { sandbox, cols, rows, since } => workit.screen(&sandbox.as_str().into(), cols, rows, since).map(Reply::View),
        Ask::Send { sandbox, input } => workit.send(&sandbox.as_str().into(), input).map(done),
    }
}

fn actor(caller: Option<SandboxId>) -> Actor {
    caller.map_or(Actor::Outside, Actor::Inside)
}

fn reference(work: &str, name: &str) -> Result<Reference, Error> {
    Ok(Reference { work: work.into(), name: name.parse()? })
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
    Screen { cols: u16, rows: u16, since: Option<u64> },
    Peek,
    Send(Input),
}

/// Answers what only reads or types into a sandbox's terminal, off the
/// event loop thread; any other request is handed back. A screen shown is
/// told to the event loop afterwards, so its Work's wait counts as seen.
async fn at_terminal(terminals: &Terminals, inbox: &Sender<Event>, ask: Ask) -> Result<Reply, Ask> {
    let (sandbox, reach) = match ask {
        Ask::Screen { sandbox, cols, rows, since } => (sandbox, Reach::Screen { cols, rows, since }),
        Ask::Peek { sandbox } => (sandbox, Reach::Peek),
        Ask::Send { sandbox, input } => (sandbox, Reach::Send(input)),
        ask => return Err(ask),
    };
    let sandbox = SandboxId::from(sandbox.as_str());
    let Some(terminal) = terminals.lock().unwrap().get(&sandbox).cloned() else {
        return Ok(Reply::Refused(format!("sandbox {sandbox} is not open")));
    };
    let inbox = inbox.clone();
    let reached = tokio::task::spawn_blocking(move || match reach {
        Reach::Screen { cols, rows, since } => {
            terminal.resize(cols, rows);
            let view = terminal.view(since)?;
            inbox.send(Event::Seen(sandbox)).unwrap_or(());
            Ok(Reply::View(view))
        }
        Reach::Peek => terminal.peek().map(Reply::Screen),
        Reach::Send(input) => {
            terminal.send(input);
            Ok(Reply::Done)
        }
    });
    let replied: Result<Reply, Error> = reached.await.unwrap_or_else(|error| Err(io::Error::other(error).into()));
    Ok(replied.unwrap_or_else(|error| Reply::Refused(error.to_string())))
}
