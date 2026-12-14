//! The TUI, `workit` with no arguments: it keeps asking the server for the
//! Works and, while attached, for the sandbox's screen, and turns keys and
//! clicks into what `App` asks for.

mod app;
mod tree;
mod view;

use std::env;
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, KeyCode, KeyEvent,
    KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::crossterm::execute;
use terminput::Encoding;
use workit_protocol::{Ask, Command, Reply};

use crate::client::{Server, unexpected};
use app::{App, Details, Effect, Input, Tab};

const OVERVIEW_EVERY: Duration = Duration::from_millis(500);
const SCREEN_EVERY: Duration = Duration::from_millis(33);
/// How often the list is redrawn, so its icons move.
const DRAW_EVERY: Duration = Duration::from_millis(100);

pub fn run(home: &Path) -> io::Result<u8> {
    let mut server = Server::connect(home, false)?;
    let mut terminal = ratatui::init();
    execute!(io::stdout(), EnableMouseCapture, EnableBracketedPaste)?;
    let ran = drive(&mut terminal, &mut server);
    execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste)?;
    ratatui::restore();
    ran.map(|()| 0)
}

fn drive(terminal: &mut DefaultTerminal, server: &mut Server) -> io::Result<()> {
    let mut app = App::new();
    let started = Instant::now();
    let mut overview_at = Instant::now() - OVERVIEW_EVERY;
    loop {
        if overview_at.elapsed() >= OVERVIEW_EVERY {
            for effect in app.show(overview(server)?) {
                perform(&mut app, server, effect)?;
            }
            overview_at = Instant::now();
        }
        let shown = view::screen_area(&app, terminal.size()?.into());
        if let Some((sandbox, area)) = &shown {
            match server.ask(Ask::Screen { sandbox: sandbox.clone(), cols: area.width, rows: area.height })? {
                Reply::Screen(frame) => app.screen = Some(frame),
                Reply::Refused(_) if app.attached.is_some() => {
                    app.update(Input::Detach);
                    app.notice = Some("the sandbox closed".into());
                }
                Reply::Refused(_) => app.screen = None,
                other => return Err(unexpected(other)),
            }
        }
        let tick = (started.elapsed().as_millis() / DRAW_EVERY.as_millis()) as usize;
        terminal.draw(|screen| view::draw(screen, &app, tick))?;

        let wait = if shown.is_some() { SCREEN_EVERY } else { DRAW_EVERY };
        if !event::poll(wait)? {
            continue;
        }
        let area = terminal.size()?.into();
        if let Some(input) = input(&app, event::read()?, area) {
            for effect in app.update(input) {
                if perform(&mut app, server, effect)? {
                    return Ok(());
                }
            }
        }
    }
}

/// Carries out what the app asked for; true when the TUI should quit.
fn perform(app: &mut App, server: &mut Server, effect: Effect) -> io::Result<bool> {
    match effect {
        Effect::Quit => return Ok(true),
        Effect::Launch(work) => match server.ask(Ask::Launch { work })? {
            Reply::Opened { sandbox } => app.attached = Some(sandbox),
            Reply::Refused(reason) => app.notice = Some(reason),
            other => return Err(unexpected(other)),
        },
        Effect::LaunchDesk => match server.ask(Ask::LaunchDesk)? {
            Reply::Opened { .. } => {}
            Reply::Refused(reason) => app.notice = Some(reason),
            other => return Err(unexpected(other)),
        },
        Effect::Show(work) => {
            let show = Command { args: vec!["show".into(), work], dir: env::current_dir()?, stdin: None, sandbox: None };
            let ticket = match server.ask(Ask::Run(show))? {
                Reply::Output(output) if output.code == 0 => String::from_utf8_lossy(&output.stdout).into_owned(),
                Reply::Output(output) => {
                    app.notice = Some(String::from_utf8_lossy(&output.stderr).trim().to_owned());
                    return Ok(false);
                }
                other => return Err(unexpected(other)),
            };
            app.details = Some(Details { ticket, scroll: 0 });
        }
        Effect::Release(work) => {
            let release = Command { args: vec!["release".into(), work], dir: env::current_dir()?, stdin: None, sandbox: None };
            match server.ask(Ask::Run(release))? {
                Reply::Output(output) if output.code == 0 => {}
                Reply::Output(output) => app.notice = Some(String::from_utf8_lossy(&output.stderr).trim().to_owned()),
                other => return Err(unexpected(other)),
            }
        }
        Effect::Stop(work) => match server.ask(Ask::Stop { work })? {
            Reply::Done => {}
            Reply::Refused(reason) => app.notice = Some(reason),
            other => return Err(unexpected(other)),
        },
        Effect::Type { sandbox, bytes } => match server.ask(Ask::Input { sandbox, bytes })? {
            Reply::Done | Reply::Refused(_) => {}
            other => return Err(unexpected(other)),
        },
    }
    Ok(false)
}

fn overview(server: &mut Server) -> io::Result<workit_protocol::Overview> {
    match server.ask(Ask::Overview)? {
        Reply::Overview(overview) => Ok(overview),
        Reply::Refused(reason) => Err(io::Error::other(reason)),
        other => Err(unexpected(other)),
    }
}

/// What a terminal event asks of the app: while attached, everything but
/// Ctrl-] goes to the sandbox.
fn input(app: &App, event: Event, area: ratatui::layout::Rect) -> Option<Input> {
    if app.attached.is_some() {
        return match event {
            Event::Key(key) if is_detach(key) => Some(Input::Detach),
            Event::Key(key) if key.kind == KeyEventKind::Release => None,
            Event::Paste(text) => Some(Input::Type(text.into_bytes())),
            Event::Key(_) => encode(event).map(Input::Type),
            _ => None,
        };
    }
    if app.details.is_some() {
        return match event {
            Event::Key(key) if key.kind == KeyEventKind::Release => None,
            Event::Key(key) => match key.code {
                KeyCode::Up | KeyCode::Char('k') => Some(Input::Scroll(-1)),
                KeyCode::Down | KeyCode::Char('j') => Some(Input::Scroll(1)),
                KeyCode::PageUp => Some(Input::Scroll(-10)),
                KeyCode::PageDown | KeyCode::Char(' ') => Some(Input::Scroll(10)),
                KeyCode::Tab | KeyCode::Esc | KeyCode::Char('q') => Some(Input::Close),
                _ => None,
            },
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::ScrollUp => Some(Input::Scroll(-3)),
                MouseEventKind::ScrollDown => Some(Input::Scroll(3)),
                _ => None,
            },
            _ => None,
        };
    }
    if app.pausing.is_some() {
        return match event {
            Event::Key(key) if key.kind == KeyEventKind::Release => None,
            Event::Key(key) => Some(Input::Answer(key.code == KeyCode::Char('y'))),
            _ => None,
        };
    }
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => match key.code {
            KeyCode::Char('q') => Some(Input::Quit),
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => Some(Input::Quit),
            KeyCode::Char('1') => Some(Input::Tab(Tab::Inbox)),
            KeyCode::Char('2') => Some(Input::Tab(Tab::Works)),
            KeyCode::Char('3') => Some(Input::Tab(Tab::Agents)),
            KeyCode::Tab => Some(Input::Details),
            KeyCode::Up | KeyCode::Char('k') => Some(Input::Up),
            KeyCode::Down | KeyCode::Char('j') => Some(Input::Down),
            KeyCode::Left | KeyCode::Char('h') => Some(Input::Left),
            KeyCode::Right | KeyCode::Char('l') => Some(Input::Right),
            KeyCode::Enter => Some(Input::Open),
            KeyCode::Char('d') => Some(Input::Pause),
            KeyCode::Char('x') => Some(Input::Release),
            _ => None,
        },
        Event::Mouse(mouse) if mouse.kind == MouseEventKind::Down(MouseButton::Left) && view::on_desk(app, area, mouse.column, mouse.row) => {
            Some(Input::Desk)
        }
        Event::Mouse(mouse) if mouse.kind == MouseEventKind::Down(MouseButton::Left) => {
            view::work_at(app, area, mouse.column, mouse.row).map(|work| Input::Click { work, at: Instant::now() })
        }
        _ => None,
    }
}

/// Ctrl-] arrives as Ctrl-5 from terminals that send it as the 0x1d byte.
fn is_detach(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && matches!(key.code, KeyCode::Char(']' | '5'))
}

/// The bytes a terminal sends for the key.
fn encode(event: Event) -> Option<Vec<u8>> {
    let event = terminput_crossterm::to_terminput(event).ok()?;
    let mut buffer = [0; 32];
    let written = event.encode(&mut buffer, Encoding::Xterm).ok()?;
    Some(buffer[..written].to_vec())
}
