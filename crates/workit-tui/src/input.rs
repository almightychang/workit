//! What a terminal event asks of the app: keys and clicks become `Input`s,
//! and while a screen is attached its keys become the bytes a terminal
//! would send.

use std::time::Instant;

use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind};
use ratatui::layout::Rect;
use terminput::Encoding;

use crate::app::{App, Input, Tab};

/// What a terminal event asks of the app: while attached, everything but
/// Ctrl-Space goes to the sandbox.
pub fn input(app: &App, event: Event, area: Rect, now: Instant) -> Option<Input> {
    if app.attached.is_some() {
        return match event {
            Event::Key(key) if is_leave(key) => Some(Input::Detach),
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
                KeyCode::Up => Some(Input::Scroll(-1)),
                KeyCode::Down => Some(Input::Scroll(1)),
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
            KeyCode::Up => Some(Input::Up),
            KeyCode::Down => Some(Input::Down),
            KeyCode::Left => Some(Input::Left),
            KeyCode::Right => Some(Input::Right),
            KeyCode::Enter => Some(Input::Open),
            KeyCode::Char('d') => Some(Input::Pause),
            KeyCode::Char('x') => Some(Input::Release),
            KeyCode::Char(' ') if key.modifiers.is_empty() => Some(Input::Desk),
            _ => None,
        },
        Event::Mouse(mouse) if mouse.kind == MouseEventKind::Down(MouseButton::Left) => {
            crate::view::work_at(app, area, mouse.column, mouse.row).map(|work| Input::Click { work, at: now })
        }
        _ => None,
    }
}

/// Ctrl-Space, which leaves an attached screen, the Desk's or an agent's.
fn is_leave(key: KeyEvent) -> bool {
    key.kind == KeyEventKind::Press && key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char(' ')
}

/// The bytes a terminal sends for the key.
fn encode(event: Event) -> Option<Vec<u8>> {
    let event = terminput_crossterm::to_terminput(event).ok()?;
    let mut buffer = [0; 32];
    let written = event.encode(&mut buffer, Encoding::Xterm).ok()?;
    Some(buffer[..written].to_vec())
}
