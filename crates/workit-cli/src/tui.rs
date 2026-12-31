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
use workit_protocol::{Ask, ImageKind, Input, Key, KeyCode, KeyModifiers, Need, Reply};
use workit_tui::{App, Effect, Subscription, view};

use crate::client::{Link, Server, unexpected};

const OVERVIEW_EVERY: Duration = Duration::from_millis(500);
const SCREEN_EVERY: Duration = Duration::from_millis(33);
const DRAW_EVERY: Duration = Duration::from_millis(100);

pub fn run(home: &Path) -> io::Result<u8> {
    let mut server = Server::connect(home, false)?;
    let build = server.build();
    let problems = match server.ask(Ask::Doctor)? {
        Reply::Needs(needs) => needs.into_iter().filter(|need| !need.met).collect(),
        Reply::Refused(reason) => return Err(io::Error::other(reason)),
        other => return Err(unexpected(other)),
    };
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

async fn drive(terminal: &mut DefaultTerminal, mut shell: Shell, mut rx: mpsc::UnboundedReceiver<io::Result<Answer>>, problems: Vec<Need>) -> io::Result<()> {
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
            Some(answer) = rx.recv() => Message::Answer(answer),
            _ = draw.tick() => Message::Tick,
        };
        let ready = iter::from_fn(|| keys.try_recv().map(Message::Key).or_else(|_| rx.try_recv().map(Message::Answer)).ok());
        for message in iter::once(first).chain(ready) {
            let effects = match message {
                Message::Key(event) => workit_tui::input(&app, event?, area, Instant::now()).map_or_else(Vec::new, |input| app.update(input)),
                Message::Answer(answer) => {
                    let (ask, reply) = answer?;
                    app.receive(ask, reply)
                }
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

type Answer = (Ask, Reply);

enum Message {
    Key(io::Result<Event>),
    Answer(io::Result<Answer>),
    Tick,
}

fn read_keys() -> mpsc::UnboundedReceiver<io::Result<Event>> {
    let (keys, read) = mpsc::unbounded_channel();
    thread::spawn(move || {
        while keys.send(event::read()).is_ok() {}
    });
    read
}

struct Shell {
    home: PathBuf,
    build: u64,
    tx: mpsc::UnboundedSender<io::Result<Answer>>,
    typing: mpsc::UnboundedSender<Ask>,
    following: Vec<(Subscription, AbortHandle)>,
    size: watch::Sender<(u16, u16)>,
}

impl Shell {
    fn new(home: &Path, build: u64) -> (Shell, mpsc::UnboundedReceiver<io::Result<Answer>>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let (typing, typed) = mpsc::unbounded_channel();
        let shell = Shell { home: home.into(), build, tx, typing, following: Vec::new(), size: watch::Sender::new((0, 0)) };
        shell.spawn(type_in(shell.link(), typed));
        (shell, rx)
    }

    fn link(&self) -> impl Future<Output = io::Result<Link>> + Send + use<> {
        let home = self.home.clone();
        let build = self.build;
        async move { Link::connect(&home, build).await }
    }

    fn spawn(&self, task: impl Future<Output = io::Result<()>> + Send + 'static) -> AbortHandle {
        let tx = self.tx.clone();
        let task = async move {
            if let Err(error) = task.await {
                let _ = tx.send(Err(error));
            }
        };
        tokio::spawn(task).abort_handle()
    }

    fn keep(&mut self, wanted: Vec<Subscription>) {
        self.following.retain(|(subscription, task)| {
            let kept = wanted.contains(subscription);
            if !kept {
                task.abort();
            }
            kept
        });
        for subscription in wanted {
            if !self.following.iter().any(|(followed, _)| *followed == subscription) {
                let task = follow(subscription.clone(), self.link(), self.tx.clone(), self.size.subscribe());
                let handle = self.spawn(task);
                self.following.push((subscription, handle));
            }
        }
    }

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
            Effect::Ask(ask) => self.ask(ask),
            Effect::Fail(reason) => return Err(io::Error::other(reason)),
        }
        Ok(false)
    }

    fn ask(&self, ask: Ask) {
        let (link, tx) = (self.link(), self.tx.clone());
        self.spawn(async move {
            let reply = link.await?.ask(ask.clone()).await?;
            let _ = tx.send(Ok((ask, reply)));
            Ok(())
        });
    }
}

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

async fn follow(
    subscription: Subscription,
    link: impl Future<Output = io::Result<Link>> + Send,
    tx: mpsc::UnboundedSender<io::Result<Answer>>,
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
        let ask = match &subscription {
            Subscription::Poll(ask) => ask.clone(),
            Subscription::Screen(sandbox) => {
                let (cols, rows) = *size.borrow();
                Ask::Screen { sandbox: sandbox.clone(), cols, rows, since }
            }
        };
        let reply = link.ask(ask.clone()).await?;
        if let Reply::View(view) = &reply {
            since = Some(view.next);
        }
        if tx.send(Ok((ask, reply))).is_err() {
            return Ok(());
        }
    }
}

const CLIPBOARDS: [(&str, &[&str], &[&str]); 2] = [
    ("wl-paste", &["--list-types"], &["--type"]),
    ("xclip", &["-selection", "clipboard", "-o", "-t", "TARGETS"], &["-selection", "clipboard", "-o", "-t"]),
];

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
