//! The TUI's shell, `workit` with no arguments: it feeds the terminal's
//! events and the server's answers to `workit_tui`, carries out the
//! `Effect`s it returns on tasks of their own, and keeps up the
//! `Subscription`s it asks for. The loop waits on none of them, so keys and drawing never wait
//! on the server.

use std::collections::BTreeMap;
use std::env;
use std::io::{self, Write};
use std::iter;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::{execute, terminal};
use tokio::sync::{mpsc, watch};
use tokio::task::AbortHandle;
use tokio::time::{MissedTickBehavior, interval};
use workit_core::Agent;
use workit_protocol::{Ask, Command, ImageKind, Input, Key, KeyCode, KeyModifiers, Reply};
use workit_tui::{App, Effect, Problem, Response, Subscription, view};

use crate::client::{Link, Server, unexpected};
use crate::doctor;

const OVERVIEW_EVERY: Duration = Duration::from_millis(500);
const SCREEN_EVERY: Duration = Duration::from_millis(33);
/// How often the list is redrawn, so its icons move.
const DRAW_EVERY: Duration = Duration::from_millis(100);

pub fn run(home: &Path) -> io::Result<u8> {
    let build = Server::connect(home, false)?.build();
    let problems = doctor::problems();
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let mut screen = ratatui::init();
    execute!(io::stdout(), EnableMouseCapture, EnableBracketedPaste)?;
    // A terminal that tells keys apart, Shift-Enter from Enter, is asked to.
    let keys_apart = terminal::supports_keyboard_enhancement().unwrap_or(false);
    if keys_apart {
        execute!(io::stdout(), PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES))?;
    }
    let ran = runtime.block_on(async {
        let (shell, rx) = Shell::new(home, build);
        drive(&mut screen, shell, rx, problems).await
    });
    if keys_apart {
        execute!(io::stdout(), PopKeyboardEnhancementFlags)?;
    }
    execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste)?;
    ratatui::restore();
    ran.map(|()| 0)
}

async fn drive(terminal: &mut DefaultTerminal, mut shell: Shell, mut rx: mpsc::UnboundedReceiver<io::Result<Response>>, problems: Vec<Problem>) -> io::Result<()> {
    let mut app = App::default();
    app.problems = problems;
    let started = Instant::now();
    let mut keys = read_keys();
    let mut draw = interval(DRAW_EVERY);
    loop {
        let area = terminal.size()?.into();
        let sandbox = view::sandbox_area(&app, area);
        shell.size.send_replace((sandbox.width, sandbox.height));
        shell.keep(app.subscriptions());
        let tick = (started.elapsed().as_millis() / DRAW_EVERY.as_millis()) as usize;
        terminal.draw(|screen| view::draw(screen, &app, tick))?;

        let first = tokio::select! {
            Some(event) = keys.recv() => Message::Key(event),
            Some(response) = rx.recv() => Message::Response(response),
            _ = draw.tick() => Message::Tick,
        };
        let ready = iter::from_fn(|| keys.try_recv().map(Message::Key).or_else(|_| rx.try_recv().map(Message::Response)).ok());
        for message in iter::once(first).chain(ready) {
            let effects = match message {
                Message::Key(event) => workit_tui::input(&app, event?, area, Instant::now()).map_or_else(Vec::new, |input| app.update(input)),
                Message::Response(response) => app.receive(response?),
                Message::Tick => Vec::new(),
            };
            for effect in effects {
                if shell.perform(effect)? {
                    return Ok(());
                }
            }
        }
    }
}

/// What woke the loop. Whatever else has come by then is taken in before
/// the next draw, so a burst of wheel events is drawn once.
enum Message {
    Key(io::Result<Event>),
    Response(io::Result<Response>),
    Tick,
}

/// The terminal's events, read on a thread of their own since reading
/// blocks.
fn read_keys() -> mpsc::UnboundedReceiver<io::Result<Event>> {
    let (keys, read) = mpsc::unbounded_channel();
    thread::spawn(move || {
        while keys.send(event::read()).is_ok() {}
    });
    read
}

/// What the TUI's tasks share: where to reach the server, where to send
/// what it answered, and what keeps running.
struct Shell {
    home: PathBuf,
    build: u64,
    tx: mpsc::UnboundedSender<io::Result<Response>>,
    /// Keys and the mouse for sandboxes, sent in order over one connection.
    typing: mpsc::UnboundedSender<Ask>,
    following: BTreeMap<Subscription, AbortHandle>,
    /// The size the screen of the sandbox a person interacts with is drawn at.
    size: watch::Sender<(u16, u16)>,
}

impl Shell {
    /// The shell, and where the loop receives what its tasks send.
    fn new(home: &Path, build: u64) -> (Shell, mpsc::UnboundedReceiver<io::Result<Response>>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let (typing, typed) = mpsc::unbounded_channel();
        let shell = Shell { home: home.into(), build, tx, typing, following: BTreeMap::new(), size: watch::Sender::new((0, 0)) };
        shell.spawn(type_in(shell.link(), typed));
        (shell, rx)
    }

    fn link(&self) -> impl Future<Output = io::Result<Link>> + Send + use<> {
        let home = self.home.clone();
        let build = self.build;
        async move { Link::connect(&home, build).await }
    }

    /// Runs the task, telling the loop if it fails.
    fn spawn(&self, task: impl Future<Output = io::Result<()>> + Send + 'static) -> AbortHandle {
        let tx = self.tx.clone();
        let task = async move {
            if let Err(error) = task.await {
                let _ = tx.send(Err(error));
            }
        };
        tokio::spawn(task).abort_handle()
    }

    /// Starts following what the app now wants and stops what it no longer
    /// does.
    fn keep(&mut self, wanted: Vec<Subscription>) {
        self.following.retain(|subscription, task| {
            let kept = wanted.contains(subscription);
            if !kept {
                task.abort();
            }
            kept
        });
        for subscription in wanted {
            if !self.following.contains_key(&subscription) {
                let task = follow(subscription.clone(), self.link(), self.tx.clone(), self.size.subscribe());
                let handle = self.spawn(task);
                self.following.insert(subscription, handle);
            }
        }
    }

    /// Carries out what the app asked for; true when the TUI should quit.
    fn perform(&self, effect: Effect) -> io::Result<bool> {
        let closed = || io::Error::other("the TUI stopped typing");
        match effect {
            Effect::Quit => return Ok(true),
            Effect::Copy(text) => {
                let encoded = base64::engine::general_purpose::STANDARD.encode(text);
                write!(io::stdout(), "\x1b]52;c;{encoded}\x07")?;
                io::stdout().flush()?;
            }
            Effect::Send { sandbox, input } => self.typing.send(Ask::Send { sandbox, input }).map_err(|_| closed())?,
            Effect::PasteClipboard(sandbox) => {
                let typing = self.typing.clone();
                self.spawn(async move {
                    let pasted = tokio::task::spawn_blocking(clipboard_image).await.map_err(io::Error::other)?;
                    let input = pasted.map_or(Input::Key(Key::new(KeyCode::Char('v')).modifiers(KeyModifiers::CTRL)), |(bytes, kind)| Input::Image { bytes, kind });
                    typing.send(Ask::Send { sandbox, input }).map_err(|_| io::Error::other("the TUI stopped typing"))
                });
            }
            Effect::Launch(work) => self.ask(Ask::Launch { agent: work.clone() }, |reply| opened(reply, Some(work))),
            Effect::LaunchDesk => self.ask(Ask::Launch { agent: Agent::Desk.to_string() }, |reply| opened(reply, None)),
            Effect::OpenShell(work) => self.ask(Ask::OpenShell { work: work.clone() }, |reply| opened(reply, Some(work))),
            Effect::Show(work) => self.ask(Ask::Brief { work: work.clone() }, |reply| match reply {
                Reply::Brief(brief) => Ok(Some(Response::Brief { work, brief })),
                reply => done(reply),
            }),
            Effect::Stop(work) => self.ask(Ask::Stop { agent: work }, done),
            Effect::Release(work) => self.ask(Ask::Release { work }, done),
            Effect::Dismiss(work) => self.ask(Ask::Dismiss { work }, done),
            Effect::Move { work, to } => {
                let args = ["edit", &work, "--status", &to.to_string()].map(String::from).to_vec();
                self.ask(Ask::Run(Command { args, dir: env::current_dir()?, stdin: None }), |reply| moved(reply, work));
            }
        }
        Ok(false)
    }

    /// Asks the server on a connection of its own, and tells the loop what
    /// the answer means for the app.
    fn ask(&self, ask: Ask, meaning: impl FnOnce(Reply) -> io::Result<Option<Response>> + Send + 'static) {
        let (link, tx) = (self.link(), self.tx.clone());
        self.spawn(async move {
            let reply = link.await?.ask(ask).await?;
            if let Some(response) = meaning(reply)? {
                let _ = tx.send(Ok(response));
            }
            Ok(())
        });
    }
}

/// Sends the keys and the mouse in the order they came.
async fn type_in(link: impl Future<Output = io::Result<Link>> + Send, mut typed: mpsc::UnboundedReceiver<Ask>) -> io::Result<()> {
    let mut link = link.await?;
    while let Some(ask) = typed.recv().await {
        match link.ask(ask).await? {
            Reply::Done | Reply::Refused(_) => {}
            other => return Err(unexpected(other)),
        }
    }
    Ok(())
}

/// Keeps asking for what the subscription follows, until it is aborted or,
/// for a screen, the sandbox closes.
async fn follow(
    subscription: Subscription,
    link: impl Future<Output = io::Result<Link>> + Send,
    tx: mpsc::UnboundedSender<io::Result<Response>>,
    size: watch::Receiver<(u16, u16)>,
) -> io::Result<()> {
    let mut link = link.await?;
    // Where the screen's events are read from; none on the first look, so
    // what a program did before the person came reaches no one.
    let mut since = None;
    let mut every = interval(if matches!(subscription, Subscription::Screen(_)) { SCREEN_EVERY } else { OVERVIEW_EVERY });
    every.set_missed_tick_behavior(MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        let response = match &subscription {
            Subscription::Overview => match link.ask(Ask::Overview).await? {
                Reply::Overview(overview) => Response::Overview(overview),
                Reply::Refused(reason) => return Err(io::Error::other(reason)),
                other => return Err(unexpected(other)),
            },
            Subscription::Search(query) => match link.ask(Ask::Search { query: query.clone() }).await? {
                Reply::Found(works) => Response::Found { query: query.clone(), works },
                Reply::Refused(reason) => return Err(io::Error::other(reason)),
                other => return Err(unexpected(other)),
            },
            Subscription::Peek(sandbox) => match link.ask(Ask::Peek { sandbox: sandbox.clone() }).await? {
                Reply::Screen(screen) => Response::Peeked { sandbox: sandbox.clone(), screen },
                Reply::Refused(_) => continue,
                other => return Err(unexpected(other)),
            },
            Subscription::Screen(sandbox) => {
                let (cols, rows) = *size.borrow();
                match link.ask(Ask::Screen { sandbox: sandbox.clone(), cols, rows, since }).await? {
                    Reply::View(view) => {
                        since = Some(view.next);
                        Response::Screen { sandbox: sandbox.clone(), frame: view.frame, events: view.events }
                    }
                    Reply::Refused(_) => {
                        let _ = tx.send(Ok(Response::Closed(sandbox.clone())));
                        return Ok(());
                    }
                    other => return Err(unexpected(other)),
                }
            }
        };
        if tx.send(Ok(response)).is_err() {
            return Ok(());
        }
    }
}

/// The tools that read the clipboard on a Linux desktop, Wayland's then
/// X's: how each lists what the clipboard offers, and how it reads one kind.
const CLIPBOARDS: [(&str, &[&str], &[&str]); 2] = [
    ("wl-paste", &["--list-types"], &["--type"]),
    ("xclip", &["-selection", "clipboard", "-o", "-t", "TARGETS"], &["-selection", "clipboard", "-o", "-t"]),
];

/// The image on the person's clipboard, if it holds one, read by whichever
/// tool this desktop has.
fn clipboard_image() -> Option<(Vec<u8>, ImageKind)> {
    CLIPBOARDS.into_iter().find_map(|(tool, list, read)| {
        let offered = String::from_utf8(output(tool, list)?).ok()?;
        let kind = ImageKind::ALL.into_iter().find(|kind| offered.lines().any(|offer| offer.trim() == kind.mime()))?;
        let bytes = output(tool, &[read, &[kind.mime()]].concat())?;
        (!bytes.is_empty()).then_some((bytes, kind))
    })
}

fn output(tool: &str, args: &[&str]) -> Option<Vec<u8>> {
    let ran = std::process::Command::new(tool).args(args).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output().ok()?;
    ran.status.success().then_some(ran.stdout)
}

fn opened(reply: Reply, work: Option<String>) -> io::Result<Option<Response>> {
    match reply {
        Reply::Opened { sandbox } => Ok(Some(Response::Opened { sandbox, work })),
        reply => done(reply),
    }
}

/// `workit edit --status` for a dragged Work: what it said went wrong, if
/// it failed.
fn moved(reply: Reply, work: String) -> io::Result<Option<Response>> {
    let refused = |reason: String| Ok(Some(Response::MoveRefused { work, reason }));
    match reply {
        Reply::Output(output) if output.code == 0 => Ok(None),
        Reply::Output(output) => refused(String::from_utf8_lossy(&output.stderr).trim().to_owned()),
        Reply::Refused(reason) => refused(reason),
        other => Err(unexpected(other)),
    }
}

fn done(reply: Reply) -> io::Result<Option<Response>> {
    match reply {
        Reply::Done => Ok(None),
        Reply::Refused(reason) => Ok(Some(Response::Refused(reason))),
        other => Err(unexpected(other)),
    }
}
