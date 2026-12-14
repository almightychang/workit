//! Draws the TUI. Where each Work's row lands is worked out once, in
//! `layout`, so drawing and clicking agree.

use ratatui::Frame as Screen;
use ratatui::layout::{Constraint, Layout as Split, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line as Text, Span};
use workit_protocol::{Frame, Line, ProgramStatus};

use super::app::{App, BOARD, Tab, agent_status};

const WAITING: Color = Color::Yellow;
const WORKING: Color = Color::Green;
const BLOCKED: Color = Color::Red;
const DIM: Color = Color::DarkGray;

/// Where the headings and the Works' rows go.
struct Layout<'a> {
    headings: Vec<(Rect, String, Color)>,
    rows: Vec<(Rect, &'a Line)>,
}

/// Draws the app; `tick` counts tenths of a second and moves the icons.
pub fn draw(screen: &mut Screen, app: &App, tick: usize) {
    let [body, foot] = Split::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(screen.area());
    if app.attached.is_some() {
        draw_attached(screen, app, body, foot);
        return;
    }
    let [head, body] = Split::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(body);
    screen.render_widget(header(app), head);
    let layout = layout(app, body);
    for (area, text, color) in &layout.headings {
        screen.render_widget(Text::styled(text.as_str(), Style::new().fg(*color).add_modifier(Modifier::BOLD)), *area);
    }
    for (area, line) in &layout.rows {
        let selected = app.selected.as_ref() == Some(&line.id);
        let text = match app.tab {
            Tab::Attention => attention_row(line, area.width, tick),
            Tab::Board => board_row(line, tick),
        };
        screen.render_widget(text, *area);
        if selected {
            screen.buffer_mut().set_style(*area, Style::new().fg(Color::Black).bg(Color::Cyan).add_modifier(Modifier::BOLD));
        }
    }
    if app.tab == Tab::Attention && layout.rows.is_empty() {
        screen.render_widget(Text::styled("No agent is running. Press 2 for the board and Enter to delegate a Work.", DIM), body);
    }
    screen.render_widget(footer(app), foot);
}

/// The Work whose row is under the pointer.
pub fn work_at(app: &App, area: Rect, column: u16, row: u16) -> Option<String> {
    let [body, _] = Split::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(area);
    let [_, body] = Split::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(body);
    let at = Position { x: column, y: row };
    layout(app, body).rows.into_iter().find(|(area, _)| area.contains(at)).map(|(_, line)| line.id.clone())
}

/// The size of an attached sandbox's screen: all but the bottom line.
pub fn screen_size(area: Rect) -> (u16, u16) {
    (area.width, area.height.saturating_sub(1))
}

fn layout<'a>(app: &'a App, body: Rect) -> Layout<'a> {
    let mut layout = Layout { headings: Vec::new(), rows: Vec::new() };
    match app.tab {
        Tab::Attention => {
            let agents = app.attention();
            let waiting = agents.iter().filter(|line| !is_working(line)).count();
            let sections = [("Waiting", WAITING, &agents[..waiting]), ("Working", WORKING, &agents[waiting..])];
            let mut rows = (body.y..body.bottom()).map(|y| Rect { y, height: 1, ..body });
            for (name, color, lines) in sections.into_iter().filter(|(_, _, lines)| !lines.is_empty()) {
                if let Some(row) = rows.next() {
                    layout.headings.push((row, format!("{name} ({})", lines.len()), color));
                }
                layout.rows.extend(lines.iter().map(|line| (line, rows.next())).map_while(|(line, row)| Some((row?, *line))));
                rows.next();
            }
        }
        Tab::Board => {
            let areas = Split::horizontal([Constraint::Fill(1); BOARD.len()]).spacing(1).split(body);
            for ((column, status), area) in app.columns().into_iter().zip(BOARD).zip(areas.iter()) {
                layout.headings.push((Rect { height: 1, ..*area }, format!("{status} ({})", column.len()), Color::Blue));
                let height = usize::from(area.height.saturating_sub(1));
                let at = column.iter().position(|line| app.selected.as_ref() == Some(&line.id)).unwrap_or(0);
                let skip = (at + 1).saturating_sub(height);
                for (row, line) in column.into_iter().skip(skip).take(height).enumerate() {
                    layout.rows.push((Rect { y: area.y + 1 + row as u16, height: 1, ..*area }, line));
                }
            }
        }
    }
    layout
}

fn is_working(line: &Line) -> bool {
    matches!(agent_status(line), None | Some((ProgramStatus::Working, _)))
}

fn header(app: &App) -> Text<'static> {
    let waiting = app.attention().iter().filter(|line| !is_working(line)).count();
    let tab = |key: &str, name: &str, on: bool| {
        let style = if on { Style::new().add_modifier(Modifier::BOLD | Modifier::UNDERLINED) } else { Style::new().fg(DIM) };
        Span::styled(format!("[{key}] {name}"), style)
    };
    Text::from(vec![
        Span::styled("workit  ", Style::new().add_modifier(Modifier::BOLD)),
        tab("1", "Attention", app.tab == Tab::Attention),
        Span::styled(format!(" {waiting}   "), Style::new().fg(WAITING)),
        tab("2", "Board", app.tab == Tab::Board),
    ])
}

fn attention_row(line: &Line, width: u16, tick: usize) -> Text<'static> {
    let (state, color) = match agent_status(line) {
        Some((ProgramStatus::Working, _)) => ("working".to_owned(), WORKING),
        Some((status, seconds)) => (format!("{} {}", word(status), ago(seconds)), WAITING),
        None => ("starting".to_owned(), DIM),
    };
    let title_width = usize::from(width).saturating_sub(2 + 16 + 13 + 16);
    Text::from(vec![
        icon(line, tick),
        Span::styled(format!("{:<16}", clip(project(line), 15)), Color::Magenta),
        Span::raw(format!("{:<13}", line.status)),
        Span::raw(format!("{:<title_width$}", clip(&line.title, title_width.saturating_sub(1)))),
        Span::styled(format!("{state:>15} "), color),
    ])
}

fn board_row(line: &Line, tick: usize) -> Text<'static> {
    Text::from(vec![icon(line, tick), Span::styled(format!("{} ", project(line)), Color::Magenta), Span::raw(line.title.clone())])
}

/// The Work's agent at a glance, moving while it works and blinking while
/// it waits for an answer; a Work without one shows whether it is blocked.
fn icon(line: &Line, tick: usize) -> Span<'static> {
    const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    let (symbol, style) = match (&line.agent, agent_status(line)) {
        (None, _) if line.blocked => ("⊘", Style::new().fg(BLOCKED)),
        (None, _) => (" ", Style::new()),
        (Some(_), None) => ("·", Style::new().fg(DIM)),
        (Some(_), Some((status, _))) => match status {
            ProgramStatus::Working => (SPINNER[tick % SPINNER.len()], Style::new().fg(WORKING)),
            ProgramStatus::Blocked if (tick / 5).is_multiple_of(2) => ("?", Style::new().fg(BLOCKED).add_modifier(Modifier::BOLD)),
            ProgramStatus::Blocked => ("?", Style::new().fg(DIM)),
            ProgramStatus::Done => ("✓", Style::new().fg(WAITING)),
            ProgramStatus::Idle => ("○", Style::new().fg(WAITING)),
            ProgramStatus::Error => ("✗", Style::new().fg(BLOCKED)),
        },
    };
    Span::styled(format!("{symbol} "), style)
}

fn footer(app: &App) -> Text<'static> {
    if let Some(notice) = &app.notice {
        return Text::styled(notice.clone(), BLOCKED);
    }
    let selected = app.selected_line().map(|line| format!("{} {}  {}   ", line.id, project(line), line.title)).unwrap_or_default();
    let open = if app.selected_line().is_some_and(|line| line.agent.is_some()) { "attach" } else { "delegate" };
    Text::from(vec![
        Span::raw(selected),
        Span::styled(format!("[Enter] {open}  [Tab] switch  [q] quit"), DIM),
    ])
}

fn draw_attached(screen: &mut Screen, app: &App, body: Rect, foot: Rect) {
    if let Some(frame) = &app.screen {
        paint(screen, frame, body);
    }
    let line = app.lines.iter().find(|line| line.agent.as_ref().map(|agent| &agent.sandbox) == app.attached.as_ref());
    let title = line.map(|line| format!("{}  {}", line.id, line.title)).unwrap_or_else(|| app.attached.clone().unwrap_or_default());
    let bar = Text::from(vec![Span::raw(format!("{title}   ")), Span::styled("[Ctrl-]] detach", DIM)]);
    screen.render_widget(bar.style(Style::new().bg(Color::Rgb(22, 27, 34))), foot);
}

/// Copies a sandbox's frame into the screen, cell by cell.
fn paint(screen: &mut Screen, frame: &Frame, area: Rect) {
    let buffer = screen.buffer_mut();
    for (at, cell) in frame.cells.iter().enumerate() {
        let (x, y) = ((at % usize::from(frame.cols)) as u16, (at / usize::from(frame.cols)) as u16);
        if cell.spacer || x >= area.width || y >= area.height {
            continue;
        }
        let mut style = Style::new();
        if let Some([r, g, b]) = cell.fg {
            style = style.fg(Color::Rgb(r, g, b));
        }
        if let Some([r, g, b]) = cell.bg {
            style = style.bg(Color::Rgb(r, g, b));
        }
        for (on, modifier) in [
            (cell.bold, Modifier::BOLD),
            (cell.italic, Modifier::ITALIC),
            (cell.faint, Modifier::DIM),
            (cell.underline, Modifier::UNDERLINED),
            (cell.inverse, Modifier::REVERSED),
        ] {
            if on {
                style = style.add_modifier(modifier);
            }
        }
        let symbol = if cell.text.is_empty() { " " } else { cell.text.as_str() };
        buffer[(area.x + x, area.y + y)].set_symbol(symbol).set_style(style);
    }
    if let Some((x, y)) = frame.cursor.filter(|(x, y)| *x < area.width && *y < area.height) {
        screen.set_cursor_position(Position { x: area.x + x, y: area.y + y });
    }
}

fn project(line: &Line) -> &str {
    line.project.as_deref().unwrap_or("-")
}

fn word(status: ProgramStatus) -> &'static str {
    match status {
        ProgramStatus::Idle => "idle",
        ProgramStatus::Working => "working",
        ProgramStatus::Blocked => "blocked",
        ProgramStatus::Done => "done",
        ProgramStatus::Error => "error",
    }
}

fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        _ => format!("{}h", seconds / 3600),
    }
}

fn clip(text: &str, width: usize) -> String {
    match text.char_indices().nth(width) {
        Some((cut, _)) if width > 0 => format!("{}…", &text[..text.char_indices().nth(width - 1).map_or(cut, |(at, _)| at)]),
        _ => text.to_owned(),
    }
}
