//! What a terminal event asks of the app: keys and clicks become `Input`s,
//! and while a person interacts with a sandbox its keys and pastes go to the
//! sandbox as they are and its mouse to a cell of the sandbox's screen.

use std::time::Instant;

use ratatui::crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use workit_protocol::{Key, KeyCode as Code, KeyModifiers as Modifiers, Mouse, MouseAction, MouseButton as Button};

use crate::app::{App, Details, Front, Input, Tab};
use crate::search::Search;
use crate::view::{self, Spot};

/// What a terminal event asks of the app, by where the person is.
pub fn input(app: &App, event: Event, area: Rect, now: Instant) -> Option<Input> {
    if matches!(&event, Event::Key(key) if key.kind == KeyEventKind::Release) {
        return None;
    }
    match &app.front {
        Front::List => at_list(app, event, area, now),
        Front::Search(search) => at_search(app, search, event, area),
        Front::Details(details) => at_details(details, event),
        Front::Pausing(_) => at_question(event),
        Front::Sandbox(_) => in_sandbox(app, event, area),
    }
}

fn at_list(app: &App, event: Event, area: Rect, now: Instant) -> Option<Input> {
    match event {
        Event::Key(key) => app.act_for(key.code).map(Input::Act).or(match key.code {
            KeyCode::Char('q') => Some(Input::Quit),
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => Some(Input::Quit),
            KeyCode::Char('1') => Some(Input::Tab(Tab::Inbox)),
            KeyCode::Char('2') => Some(Input::Tab(Tab::Works)),
            KeyCode::Char('3') => Some(Input::Tab(Tab::Agents)),
            KeyCode::Char('/') if app.page.is_none() => Some(Input::Search),
            KeyCode::Tab => Some(Input::Details),
            KeyCode::Up => Some(Input::Up),
            KeyCode::Down => Some(Input::Down),
            KeyCode::Left => Some(Input::Left),
            KeyCode::Right => Some(Input::Right),
            KeyCode::Char(' ') if key.modifiers.is_empty() => Some(Input::Desk),
            KeyCode::Backspace => Some(Input::Back),
            _ => None,
        }),
        Event::Mouse(mouse) => {
            let (column, row) = (mouse.column, mouse.row);
            match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) => match view::row_at(app, area, column, row) {
                    Some(work) => Some(Input::Click { work, at: now, on_row: true }),
                    None => view::work_at(app, area, column, row).map(|work| Input::Click { work, at: now, on_row: false }),
                },
                MouseEventKind::Drag(MouseButton::Left) => Some(Input::Hover(view::status_at(app, area, column, row))),
                MouseEventKind::Up(MouseButton::Left) => Some(Input::Drop(view::status_at(app, area, column, row))),
                _ => None,
            }
        }
        _ => None,
    }
}

fn at_search(app: &App, search: &Search, event: Event, area: Rect) -> Option<Input> {
    match event {
        Event::Key(key) => match key.code {
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => Some(Input::Quit),
            KeyCode::Char(_) if key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => None,
            KeyCode::Char(char) => Some(Input::Write(char.into())),
            KeyCode::Backspace => Some(Input::Erase),
            KeyCode::Up => Some(Input::Step(-1)),
            KeyCode::Down => Some(Input::Step(1)),
            KeyCode::Enter => search.chosen().map(|work| Input::Visit(work.clone())),
            KeyCode::Esc => Some(Input::Close),
            _ => None,
        },
        Event::Paste(text) => Some(Input::Write(text)),
        Event::Mouse(mouse) if mouse.kind == MouseEventKind::Down(MouseButton::Left) => view::work_at(app, area, mouse.column, mouse.row).map(Input::Visit),
        _ => None,
    }
}

fn at_details(details: &Details, event: Event) -> Option<Input> {
    let along = |by: i16| if details.on_graph() { Input::Pick(by.into()) } else { Input::Scroll(by) };
    match event {
        Event::Key(key) => match key.code {
            KeyCode::Up => Some(along(-1)),
            KeyCode::Down => Some(along(1)),
            KeyCode::PageUp => Some(Input::Scroll(-10)),
            KeyCode::PageDown | KeyCode::Char(' ') => Some(Input::Scroll(10)),
            KeyCode::Enter if details.on_graph() => Some(Input::Go),
            KeyCode::Left => Some(Input::Turn(-1)),
            KeyCode::Right => Some(Input::Turn(1)),
            KeyCode::Tab | KeyCode::Esc | KeyCode::Char('q') => Some(Input::Close),
            _ => None,
        },
        Event::Mouse(mouse) => match mouse.kind {
            MouseEventKind::ScrollUp => Some(Input::Scroll(-3)),
            MouseEventKind::ScrollDown => Some(Input::Scroll(3)),
            _ => None,
        },
        _ => None,
    }
}

fn at_question(event: Event) -> Option<Input> {
    match event {
        Event::Key(key) => Some(Input::Answer(key.code == KeyCode::Char('y'))),
        _ => None,
    }
}

/// Everything but the keys that leave the sandbox and a click on the
/// sidebar goes to the sandbox.
fn in_sandbox(app: &App, event: Event, area: Rect) -> Option<Input> {
    match event {
        Event::Paste(text) => Some(Input::Paste(text)),
        Event::Key(_) => key(event).map(|key| if leaves(key) { Input::Leave } else { Input::Key(key) }),
        Event::Mouse(mouse) => match (mouse.kind, view::spot_at(app, area, mouse.column, mouse.row)) {
            (MouseEventKind::Down(MouseButton::Left), Some(Spot::Sandbox(sandbox))) => Some(Input::Switch(sandbox)),
            (MouseEventKind::Down(MouseButton::Left), Some(Spot::NewShell)) => Some(Input::OpenShell),
            _ => on_screen(mouse, view::sandbox_area(app, area)).map(Input::Mouse),
        },
        _ => None,
    }
}

/// The mouse at a cell of the sandbox's screen drawn in `screen`, if it is
/// over it.
fn on_screen(mouse: MouseEvent, screen: Rect) -> Option<Mouse> {
    if !screen.contains(Position { x: mouse.column, y: mouse.row }) {
        return None;
    }
    let button = |button| match button {
        MouseButton::Left => Button::Left,
        MouseButton::Middle => Button::Middle,
        MouseButton::Right => Button::Right,
    };
    let (action, button) = match mouse.kind {
        MouseEventKind::Down(pressed) => (MouseAction::Press, Some(button(pressed))),
        MouseEventKind::Up(released) => (MouseAction::Release, Some(button(released))),
        MouseEventKind::Drag(held) => (MouseAction::Motion, Some(button(held))),
        MouseEventKind::Moved => (MouseAction::Motion, None),
        MouseEventKind::ScrollUp => (MouseAction::Press, Some(Button::WheelUp)),
        MouseEventKind::ScrollDown => (MouseAction::Press, Some(Button::WheelDown)),
        MouseEventKind::ScrollLeft | MouseEventKind::ScrollRight => return None,
    };
    Some(Mouse { action, button, col: mouse.column - screen.x, row: mouse.row - screen.y })
}

/// The keys that leave the sandbox a person interacts with: Ctrl-Space,
/// and Ctrl-] because macOS takes Ctrl-Space to switch input sources. A
/// terminal that does not tell keys apart sends Ctrl-] as crossterm reads
/// Ctrl-5.
const LEAVE: [(Code, Modifiers); 3] = [(Code::Char(' '), Modifiers::CTRL), (Code::Char(']'), Modifiers::CTRL), (Code::Char('5'), Modifiers::CTRL)];

fn key(event: Event) -> Option<Key> {
    match terminput_crossterm::to_terminput(event).ok()? {
        terminput::Event::Key(key) => Some(key),
        _ => None,
    }
}

fn leaves(key: Key) -> bool {
    LEAVE.contains(&(key.code, key.modifiers))
}

#[cfg(test)]
mod tests {
    use ratatui::crossterm::event::{KeyEvent, KeyModifiers, MouseEvent};
    use workit_core::Workspace;
    use workit_protocol::{Agent, Ask, Reply};

    use super::*;
    use crate::app::tests::{app, brief, related, showing};

    #[test]
    fn the_mouse_over_the_desk_reaches_it_at_its_own_cell_and_not_elsewhere() {
        let mut app = app();
        app.desk = Some(Agent { sandbox: "desk".into(), account: "claude".parse().unwrap(), running: 0, status: None });
        app.enter("desk".into(), Workspace::Desk);
        let area = Rect::new(0, 0, 100, 40);
        let inside = view::sandbox_area(&app, area);
        let click = |column, row| Event::Mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column, row, modifiers: KeyModifiers::NONE });

        let at = |input| match input {
            Some(Input::Mouse(mouse)) => Some((mouse.col, mouse.row)),
            _ => None,
        };
        assert_eq!(at(input(&app, click(inside.x + 2, inside.y + 3), area, Instant::now())), Some((2, 3)));
        assert_eq!(at(input(&app, click(0, 0), area, Instant::now())), None, "the list around the box is not the Desk's");
    }

    #[test]
    fn ctrl_space_and_ctrl_bracket_leave_the_sandbox_and_other_keys_reach_it() {
        let mut app = app();
        app.enter("desk".into(), Workspace::Desk);
        let area = Rect::new(0, 0, 100, 40);
        let ctrl = |c| Event::Key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));

        assert!(matches!(input(&app, ctrl(' '), area, Instant::now()), Some(Input::Leave)));
        assert!(matches!(input(&app, ctrl('5'), area, Instant::now()), Some(Input::Leave)), "crossterm reads Ctrl-] as Ctrl-5");
        assert!(matches!(input(&app, ctrl(']'), area, Instant::now()), Some(Input::Leave)), "and as itself from a terminal that tells keys apart");
        assert!(matches!(input(&app, ctrl('a'), area, Instant::now()), Some(Input::Key(key)) if key.code == workit_protocol::KeyCode::Char('a')));
    }

    #[test]
    fn in_the_details_up_and_down_pick_on_the_graph_and_scroll_beside_it() {
        let mut app = related();
        showing(&mut app, "todo", brief(&[]));
        let area = Rect::new(0, 0, 100, 40);
        let press = |app: &mut App, code| {
            let input = input(app, Event::Key(KeyEvent::new(code, KeyModifiers::NONE)), area, Instant::now()).unwrap();
            app.update(input);
        };
        press(&mut app, KeyCode::Down);
        assert_eq!(app.picked().map(|line| line.id.as_str()), Some("later"));
        press(&mut app, KeyCode::Right);
        press(&mut app, KeyCode::Down);
        assert_eq!(app.picked().map(|line| line.id.as_str()), Some("later"));
        assert_eq!(app.details().map(|details| details.scroll), Some(1));
        press(&mut app, KeyCode::Left);
        press(&mut app, KeyCode::Up);
        assert_eq!(app.picked().map(|line| line.id.as_str()), Some("todo"));
    }

    #[test]
    fn in_the_search_every_letter_is_typed_and_enter_and_esc_leave_works_alone() {
        let mut app = app();
        app.update(Input::Tab(Tab::Inbox));
        let area = Rect::new(0, 0, 100, 40);
        let key = |app: &App, code| input(app, Event::Key(KeyEvent::new(code, KeyModifiers::NONE)), area, Instant::now());
        for tab in [Tab::Works, Tab::Agents, Tab::Inbox] {
            app.update(Input::Tab(tab));
            assert_eq!(key(&app, KeyCode::Char('/')), Some(Input::Search), "{tab:?}");
        }
        app.update(Input::Search);
        for char in "qdx123/ 병".chars() {
            assert_eq!(key(&app, KeyCode::Char(char)), Some(Input::Write(char.into())));
        }
        assert_eq!(input(&app, Event::Paste("https://a/b".into()), area, Instant::now()), Some(Input::Write("https://a/b".into())));
        assert_eq!(key(&app, KeyCode::Esc), Some(Input::Close), "not the Inbox's dismiss");
        assert_eq!(key(&app, KeyCode::Tab), None);
        let first = app.lines[0].id.clone();
        assert_eq!(key(&app, KeyCode::Enter), Some(Input::Visit(first)));

        app.update(Input::Write("w".into()));
        assert_eq!(key(&app, KeyCode::Enter), None, "the results are not yet the query's");
        app.receive(Ask::Search { query: "w".into() }, Reply::Found(Vec::new()));
        assert_eq!(key(&app, KeyCode::Enter), None, "nothing to go to");
        assert_eq!(input(&app, Event::Key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)), area, Instant::now()), Some(Input::Quit));
    }

    #[test]
    fn in_the_details_enter_goes_to_the_work_picked_on_the_graph() {
        let mut app = related();
        showing(&mut app, "todo", brief(&[]));
        let area = Rect::new(0, 0, 100, 40);
        let enter = |app: &App| input(app, Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)), area, Instant::now());
        assert_eq!(enter(&app), Some(Input::Go));
        app.update(Input::Turn(1));
        assert_eq!(enter(&app), None, "not beside the graph");
    }
}
