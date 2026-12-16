//! The TUI's shell, `workit` with no arguments: it keeps asking the server
//! for the Works and, while a person interacts with a sandbox, for its screen, feeds the
//! terminal's events to `workit_tui`, and carries out the `Effect`s it
//! returns.

use std::io::{self, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use base64::Engine;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture};
use ratatui::crossterm::execute;
use workit_core::Agent;
use workit_protocol::{Ask, Reply};
use workit_tui::{App, Details, Effect, Input, view};

use crate::client::{Server, unexpected};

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
    let mut app = App::default();
    let started = Instant::now();
    let mut overview_at = Instant::now() - OVERVIEW_EVERY;
    loop {
        if overview_at.elapsed() >= OVERVIEW_EVERY {
            for effect in app.show(overview(server)?) {
                perform(&mut app, server, effect)?;
            }
            for sandbox in app.waited_on() {
                if let Reply::Screen(screen) = server.ask(Ask::Peek { sandbox: sandbox.clone() })? {
                    app.peeked(sandbox, &screen);
                }
            }
            overview_at = Instant::now();
        }
        if let Some(sandbox) = app.interacting.clone() {
            let area = view::sandbox_area(&app, terminal.size()?.into());
            match server.ask(Ask::Screen { sandbox, cols: area.width, rows: area.height })? {
                Reply::Screen(frame) => app.screen = Some(frame),
                Reply::Refused(_) => {
                    app.update(Input::Closed);
                }
                other => return Err(unexpected(other)),
            }
        }
        let tick = (started.elapsed().as_millis() / DRAW_EVERY.as_millis()) as usize;
        terminal.draw(|screen| view::draw(screen, &app, tick))?;

        let wait = if app.interacting.is_some() { SCREEN_EVERY } else { DRAW_EVERY };
        if !event::poll(wait)? {
            continue;
        }
        let area = terminal.size()?.into();
        if let Some(input) = workit_tui::input(&app, event::read()?, area, Instant::now()) {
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
        Effect::Launch(work) => match server.ask(Ask::Launch { agent: work.clone() })? {
            Reply::Opened { sandbox } => app.enter(sandbox, Some(work)),
            Reply::Refused(reason) => app.notice = Some(reason),
            other => return Err(unexpected(other)),
        },
        Effect::OpenShell(work) => match server.ask(Ask::OpenShell { work: work.clone() })? {
            Reply::Opened { sandbox } => app.enter(sandbox, Some(work)),
            Reply::Refused(reason) => app.notice = Some(reason),
            other => return Err(unexpected(other)),
        },
        Effect::LaunchDesk => match server.ask(Ask::Launch { agent: Agent::Desk.to_string() })? {
            Reply::Opened { .. } => {}
            Reply::Refused(reason) => app.notice = Some(reason),
            other => return Err(unexpected(other)),
        },
        Effect::Show(work) => match server.ask(Ask::Ticket { work: work.clone() })? {
            Reply::Ticket(ticket) => app.details = Some(Details { work, ticket, scroll: 0 }),
            Reply::Refused(reason) => app.notice = Some(reason),
            other => return Err(unexpected(other)),
        },
        Effect::Release(work) => match server.ask(Ask::Release { work })? {
            Reply::Done => {}
            Reply::Refused(reason) => app.notice = Some(reason),
            other => return Err(unexpected(other)),
        },
        Effect::Dismiss(work) => match server.ask(Ask::Dismiss { work })? {
            Reply::Done => {}
            Reply::Refused(reason) => app.notice = Some(reason),
            other => return Err(unexpected(other)),
        },
        Effect::Stop(work) => match server.ask(Ask::Stop { agent: work })? {
            Reply::Done => {}
            Reply::Refused(reason) => app.notice = Some(reason),
            other => return Err(unexpected(other)),
        },
        Effect::Type { sandbox, bytes } => match server.ask(Ask::Input { sandbox, bytes })? {
            Reply::Done | Reply::Refused(_) => {}
            other => return Err(unexpected(other)),
        },
        Effect::Copy(text) => {
            let encoded = base64::engine::general_purpose::STANDARD.encode(text);
            write!(io::stdout(), "\x1b]52;c;{encoded}\x07")?;
            io::stdout().flush()?;
        }
        Effect::Mouse { sandbox, mouse } => match server.ask(Ask::Mouse { sandbox, mouse })? {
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
