//! Draws the TUI. Where each Work's row lands is worked out once, in
//! `layout`, so drawing and clicking agree.

use ratatui::Frame as Screen;
use ratatui::layout::{Constraint, Layout as Split, Margin, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line as Text, Span};
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph, Wrap};
use workit_core::work::Status;
use workit_protocol::{Frame, Line, ProgramStatus, Workspace};

use super::app::{App, Attention, COLUMNS, Details, OPEN, Tab, attention, report};
use super::tree::{Earlier, lineage};

const WAITING: Color = Color::Yellow;
const WORKING: Color = Color::Green;
const BLOCKED: Color = Color::Red;
const DIM: Color = Color::DarkGray;
/// The cells the agent's icon and the Work's status icon take, a space after
/// each included.
const AGENT: usize = 2;
const STATUS: usize = 2;
/// The width of a folded Works column, which shows its icon and count.
const FOLDED: u16 = 5;

/// Where the headings and the Works' rows go, and how each row reads.
struct Layout<'a> {
    /// Where the list goes, for saying that it is empty.
    list: Rect,
    headings: Vec<(Rect, Text<'static>)>,
    boxes: Vec<Boxed>,
    /// Folded Works columns, each opening at its first Work when clicked.
    folds: Vec<(Rect, &'a Line)>,
    rows: Vec<(Rect, &'a Line)>,
}

/// A Works column's box, with how many of its Works are scrolled out of
/// sight above and below.
struct Boxed {
    area: Rect,
    title: Text<'static>,
    border: Color,
    above: usize,
    below: usize,
}

/// Draws the app; `tick` counts tenths of a second and moves the icons.
pub fn draw(screen: &mut Screen, app: &App, tick: usize) {
    if app.attached.is_some() && !app.desk_focused() {
        let [body, foot] = Split::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(screen.area());
        draw_attached(screen, app, body, foot);
        return;
    }
    let [head, body, foot] = areas(screen.area());
    screen.render_widget(header(app), head);
    if app.tab == Tab::Inbox {
        draw_inbox_boxes(screen, app, body);
    }
    let layout = layout(app, body);
    for (area, text) in &layout.headings {
        screen.render_widget(text.clone(), *area);
    }
    for boxed in &layout.boxes {
        let hidden = |arrow: &str, count: usize| Text::from(if count > 0 { format!(" {arrow} {count} ") } else { String::new() }).right_aligned();
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(boxed.border)
            .title(boxed.title.clone())
            .title_top(hidden("↑", boxed.above))
            .title_bottom(hidden("↓", boxed.below));
        screen.render_widget(block, boxed.area);
    }
    for (area, line) in &layout.rows {
        let selected = app.selected.as_ref() == Some(&line.id);
        let text = match app.tab {
            Tab::Inbox => inbox_row(line, area.width, tick),
            Tab::Works => work_row(line, tick),
            Tab::Agents => resources_row(line, area.width, tick),
        };
        screen.render_widget(text, *area);
        if selected {
            screen.buffer_mut().set_style(*area, Style::new().fg(Color::Black).bg(Color::Cyan).add_modifier(Modifier::BOLD));
        }
    }
    if layout.rows.is_empty() && app.tab != Tab::Works {
        let empty = if app.tab == Tab::Inbox { "Nothing needs you." } else { "No Work has a workspace." };
        screen.render_widget(Text::styled(empty, DIM), layout.list);
    }
    screen.render_widget(footer(app), foot);
    if let Some(details) = &app.details {
        show_details(screen, app, details);
    }
    if let Some(line) = app.pausing.as_ref().and_then(|id| app.lines.iter().find(|line| &line.id == id)) {
        ask_to_pause(screen, line);
    }
}

/// The selected Work's history and dependencies, then its ticket, over most
/// of the screen.
fn show_details(screen: &mut Screen, app: &App, details: &Details) {
    let area = screen.area().centered(Constraint::Percentage(85), Constraint::Percentage(85));
    let title = app.selected_line().map(|line| format!(" {} ", line.title)).unwrap_or_default();
    let keys = Text::styled(" [j/k] scroll  [Tab] close ", DIM).right_aligned();
    let block = Block::bordered().border_type(BorderType::Rounded).border_style(Style::new().fg(Color::Blue)).title(title).title_bottom(keys);
    let mut lines = app.selected.as_deref().map_or(Vec::new(), |focus| lineages(app, focus));
    lines.extend(details.ticket.lines().map(Text::raw));
    let text = Paragraph::new(lines).wrap(Wrap { trim: false }).scroll((details.scroll, 0)).block(block.padding(Padding::horizontal(1)));
    screen.render_widget(Clear, area);
    screen.render_widget(text, area);
}

/// The selected Work's history and dependencies as trees, the Work marked;
/// a tree with nothing but the Work is left out.
fn lineages(app: &App, focus: &str) -> Vec<Text<'static>> {
    let kinds: [(&str, Earlier); 2] =
        [("History", |line| &line.derives_from), ("Dependencies", |line| &line.blocked_by)];
    let mut lines = Vec::new();
    for (name, earlier) in kinds {
        let nodes = lineage(&app.lines, focus, earlier);
        if nodes.is_empty() {
            continue;
        }
        lines.push(Text::styled(name, bold(Color::Magenta)));
        for node in nodes {
            let here = node.line.id == focus;
            let title = if node.again { format!("{} ↑", node.line.title) } else { node.line.title.clone() };
            lines.push(Text::from(vec![
                Span::styled(format!("  {}", node.branches), DIM),
                progress(node.line.status),
                Span::styled(if here { "▶ " } else { "" }, bold(Color::Cyan)),
                Span::styled(title, if here { bold(Color::Cyan) } else { Style::new() }),
            ]));
        }
        lines.push(Text::raw(""));
    }
    lines
}

/// Asks in the middle of the screen whether to pause a working agent.
fn ask_to_pause(screen: &mut Screen, line: &Line) {
    let question = Text::from("It is still working. Pause it?");
    let keys = Text::from(vec![Span::styled("[y] pause", bold(BLOCKED)), Span::raw("    "), Span::styled("[n] keep going", bold(WORKING))]);
    let title = format!(" {} ", clip(&line.title, 40));
    let width = (title.chars().count().max(question.width()) + 6) as u16;
    let area = screen.area().centered(Constraint::Length(width), Constraint::Length(6));
    let block = Block::bordered().border_type(BorderType::Rounded).border_style(Style::new().fg(WAITING)).title(title);
    let inside = block.inner(area).inner(Margin { horizontal: 2, vertical: 1 });
    screen.render_widget(Clear, area);
    screen.render_widget(block, area);
    let [ask, answer] = Split::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(inside);
    screen.render_widget(question, ask);
    screen.render_widget(keys, answer);
}

/// The Work whose row is under the pointer.
pub fn work_at(app: &App, area: Rect, column: u16, row: u16) -> Option<String> {
    let [_, body, _] = areas(area);
    let at = Position { x: column, y: row };
    let layout = layout(app, body);
    layout.rows.into_iter().chain(layout.folds).find(|(area, _)| area.contains(at)).map(|(_, line)| line.id.clone())
}

/// The header, the list and the footer, with room around and between them.
fn areas(screen: Rect) -> [Rect; 3] {
    let inside = screen.inner(Margin { horizontal: 1, vertical: 0 });
    let one = Constraint::Length(1);
    let [head, _, body, _, foot] = Split::vertical([one, one, Constraint::Fill(1), one, one]).areas(inside);
    [head, body, foot]
}

/// The sandbox whose screen the TUI shows, and where: a Work's agent over
/// all but the bottom line, or the running Desk beside the Inbox.
pub fn screen_area(app: &App, area: Rect) -> Option<(String, Rect)> {
    match &app.attached {
        Some(sandbox) if !app.desk_focused() => Some((sandbox.clone(), Rect { height: area.height.saturating_sub(1), ..area })),
        _ if app.tab == Tab::Inbox => app.desk.as_ref().map(|desk| (desk.sandbox.clone(), desk_box(areas(area)[1]).inner(Margin::new(1, 1)))),
        _ => None,
    }
}

/// The Inbox's box on the left, the Desk's on the right, halves apart.
fn inbox_split(body: Rect) -> [Rect; 2] {
    let [list, _, desk] = Split::horizontal([Constraint::Fill(1), Constraint::Length(1), Constraint::Fill(1)]).areas(body);
    [list, desk]
}

fn desk_box(body: Rect) -> Rect {
    inbox_split(body)[1]
}

/// The Inbox's and the Desk's boxes, the one the keys go to lit, and the
/// Desk's screen in its box.
fn draw_inbox_boxes(screen: &mut Screen, app: &App, body: Rect) {
    let [list, area] = inbox_split(body);
    let boxed = |title: &'static str, lit: bool| {
        let border = Style::new().fg(if lit { Color::Cyan } else { DIM });
        Block::bordered().border_type(BorderType::Rounded).border_style(border).title(title)
    };
    screen.render_widget(boxed(" Inbox ", !app.desk_focused()), list);
    screen.render_widget(boxed(" Desk ", app.desk_focused()), area);
    let inside = area.inner(Margin::new(1, 1));
    match (&app.desk, &app.screen) {
        (Some(_), Some(frame)) => paint(screen, frame, inside),
        _ => screen.render_widget(Text::styled("Starting the Desk…", DIM), inside),
    }
}

/// Whether the point is on the Desk's box.
pub fn on_desk(app: &App, area: Rect, column: u16, row: u16) -> bool {
    app.tab == Tab::Inbox && desk_box(areas(area)[1]).contains(Position { x: column, y: row })
}

fn layout<'a>(app: &'a App, body: Rect) -> Layout<'a> {
    let mut layout = Layout { list: body, headings: Vec::new(), boxes: Vec::new(), folds: Vec::new(), rows: Vec::new() };
    match app.tab {
        Tab::Inbox => {
            layout.list = inbox_split(body)[0].inner(Margin::new(1, 1));
            layout.rows = rows(app.inbox(), layout.list);
        }
        Tab::Agents => {
            let all = app.all();
            if !all.is_empty() {
                let labels = resource_columns(["agent", "sbx", "up", "cpu", "mem", "disk"].map(String::from));
                let indent = usize::from(body.width).saturating_sub(RESOURCES);
                layout.headings.push((Rect { height: 1, ..body }, Text::styled(format!("{:indent$}{labels}", ""), DIM)));
            }
            layout.rows = rows(all, Rect { y: body.y + 1, height: body.height.saturating_sub(1), ..body });
        }
        Tab::Works => {
            let active = app.active_column();
            let wide = |at: usize| (app.first_open..app.first_open + OPEN).contains(&at);
            let widths = (0..COLUMNS.len()).map(|at| if wide(at) { Constraint::Fill(1) } else { Constraint::Length(FOLDED) });
            let areas = Split::horizontal(widths).spacing(1).split(body);
            for (at, ((column, status), area)) in app.columns().into_iter().zip(COLUMNS).zip(areas.iter()).enumerate() {
                if !wide(at) {
                    layout.boxes.push(Boxed { area: *area, title: Text::default(), border: DIM, above: 0, below: 0 });
                    let inside = area.inner(Margin::new(1, 1));
                    layout.headings.push((Rect { height: 1, ..inside }, Text::from(vec![Span::raw(" "), progress(status)])));
                    layout.headings.push((Rect { y: inside.y + 1, height: 1, ..inside }, Text::raw(format!("{:^3}", column.len()))));
                    layout.folds.extend(column.first().map(|line| (*area, *line)));
                    continue;
                }
                let (border, heading) = if active == Some(at) { (Color::Cyan, bold(Color::Cyan)) } else { (DIM, bold(Color::Blue)) };
                let title = Text::from(vec![Span::raw(" "), progress(status), Span::styled(format!("{status} ({}) ", column.len()), heading)]);
                let inside = area.inner(Margin::new(1, 1));
                let height = usize::from(inside.height);
                let at = column.iter().position(|line| app.selected.as_ref() == Some(&line.id)).unwrap_or(0);
                let skip = (at + 1).saturating_sub(height);
                let below = column.len().saturating_sub(skip + height);
                layout.boxes.push(Boxed { area: *area, title, border, above: skip, below });
                for (row, line) in column.into_iter().skip(skip).take(height).enumerate() {
                    layout.rows.push((Rect { y: inside.y + row as u16, height: 1, ..inside }, line));
                }
            }
        }
    }
    layout
}

/// One line per Work from the top of `area`, as many as fit.
fn rows(lines: Vec<&Line>, area: Rect) -> Vec<(Rect, &Line)> {
    (area.y..area.bottom()).map(|y| Rect { y, height: 1, ..area }).zip(lines).collect()
}

fn bold(color: Color) -> Style {
    Style::new().fg(color).add_modifier(Modifier::BOLD)
}

fn header(app: &App) -> Text<'static> {
    let tab = |key: &str, name: &str, on: bool| {
        let style = if on { Style::new().add_modifier(Modifier::BOLD | Modifier::UNDERLINED) } else { Style::new().fg(DIM) };
        Span::styled(format!("[{key}] {name}"), style)
    };
    let workspaces: Vec<&Workspace> = app.lines.iter().filter_map(|line| line.workspace.as_ref()).collect();
    let total = |of: fn(&Workspace) -> Option<u64>| bytes(workspaces.iter().filter_map(|workspace| of(workspace)).reduce(|a, b| a + b));
    let sandboxes: u16 = workspaces.iter().map(|workspace| workspace.sandboxes).sum();
    let totals = format!(
        "workspaces {}  sandboxes {sandboxes}  mem {}  disk {}",
        workspaces.len(),
        total(|workspace| workspace.memory),
        total(|workspace| workspace.disk),
    );
    Text::from(vec![
        Span::styled("workit  ", Style::new().add_modifier(Modifier::BOLD)),
        tab("1", "Inbox", app.tab == Tab::Inbox),
        Span::styled(format!(" {}   ", app.inbox().len()), Style::new().fg(WAITING)),
        tab("2", "Works", app.tab == Tab::Works),
        Span::raw("   "),
        tab("3", "Agents", app.tab == Tab::Agents),
        Span::styled(format!("      {totals}"), DIM),
    ])
}

fn inbox_row(line: &Line, width: u16, tick: usize) -> Text<'static> {
    let (state, color) = match report(line) {
        Some(report) if report.status == ProgramStatus::Working => ("working".to_owned(), WORKING),
        Some(report) => (format!("{} {}", word(report.status), ago(report.ago)), WAITING),
        None => ("starting".to_owned(), DIM),
    };
    let title_width = usize::from(width).saturating_sub(AGENT + STATUS + 16 + 16);
    Text::from(vec![
        icon(attention(line), tick),
        progress(line.status),
        Span::styled(format!("{:<16}", clip(project(line), 15)), Color::Magenta),
        Span::raw(format!("{:<title_width$}", clip(&line.title, title_width.saturating_sub(1)))),
        Span::styled(format!("{state:>15} "), color),
    ])
}

/// The width of the resource columns at the right of the All table.
const RESOURCES: usize = 9 + 4 + 6 + 6 + 7 + 7;

fn resources_row(line: &Line, width: u16, tick: usize) -> Text<'static> {
    let title_width = usize::from(width).saturating_sub(AGENT + STATUS + 16 + RESOURCES);
    let agent = line.agent.as_ref();
    let workspace = line.workspace.as_ref();
    let columns = [
        agent.map_or("-".into(), |agent| agent.program.clone()),
        workspace.map_or(0, |workspace| workspace.sandboxes).to_string(),
        agent.map_or("-".into(), |agent| ago(agent.running)),
        workspace.and_then(|workspace| workspace.cpu).map_or("-".into(), |cpu| format!("{cpu}%")),
        bytes(workspace.and_then(|workspace| workspace.memory)),
        bytes(workspace.and_then(|workspace| workspace.disk)),
    ];
    Text::from(vec![
        icon(attention(line), tick),
        progress(line.status),
        Span::styled(format!("{:<16}", clip(project(line), 15)), Color::Magenta),
        Span::raw(format!("{:<title_width$}", clip(&line.title, title_width.saturating_sub(1)))),
        Span::raw(resource_columns(columns)),
    ])
}

fn resource_columns([agent, sandboxes, up, cpu, memory, disk]: [String; 6]) -> String {
    format!("{:<9}{sandboxes:>3} {up:>5} {cpu:>5} {memory:>6} {disk:>6} ", clip(&agent, 8))
}

fn bytes(bytes: Option<u64>) -> String {
    let Some(bytes) = bytes else { return "-".into() };
    let units = [("G", 1 << 30), ("M", 1 << 20), ("K", 1 << 10)];
    match units.into_iter().find(|(_, size)| bytes >= *size) {
        Some((unit, size)) if bytes < 10 * size => format!("{:.1}{unit}", bytes as f64 / size as f64),
        Some((unit, size)) => format!("{}{unit}", bytes / size),
        None => format!("{bytes}B"),
    }
}

fn work_row(line: &Line, tick: usize) -> Text<'static> {
    Text::from(vec![icon(attention(line), tick), Span::styled(format!("{} ", project(line)), Color::Magenta), Span::raw(line.title.clone())])
}

/// What an agent asks of a person: to look (red !), nothing for now
/// (grey !), or nothing while it works (a spinner).
fn icon(attention: Option<Attention>, tick: usize) -> Span<'static> {
    const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
    let (symbol, style) = match attention {
        None => ("", Style::new()),
        Some(Attention::Leave) => (SPINNER[tick % SPINNER.len()], Style::new().fg(WORKING)),
        Some(Attention::Look) => ("!", bold(BLOCKED)),
        Some(Attention::Later) => ("!", Style::new().fg(DIM)),
    };
    Span::styled(format!("{symbol:<AGENT$}"), style)
}

fn footer(app: &App) -> Text<'static> {
    if let Some(notice) = &app.notice {
        return Text::styled(notice.clone(), BLOCKED);
    }
    if app.desk_focused() {
        return Text::styled("[Ctrl-]] back to the Inbox", DIM);
    }
    let selected = app.selected_line().map(|line| format!("{} {}  {}   ", line.id, project(line), line.title)).unwrap_or_default();
    let keys = match app.selected_line() {
        Some(line) if line.agent.is_some() => "[Enter] attach  [d] pause",
        Some(line) if line.workspace.is_some() && line.conversation => "[Enter] resume  [x] release",
        Some(line) if line.workspace.is_some() => "[Enter] delegate  [x] release",
        _ => "[Enter] delegate",
    };
    let desk = if app.tab == Tab::Inbox { "  [→] Desk" } else { "" };
    Text::from(vec![Span::raw(selected), Span::styled(format!("{keys}  [Tab] details{desk}  [q] quit"), DIM)])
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

/// How far the Work has come, as a clock face filling up and ripening from grey to green.
fn progress(status: Status) -> Span<'static> {
    let (symbol, color) = match status {
        Status::Backlog => ("◌", DIM),
        Status::ToDo => ("○", Color::White),
        Status::InProgress => ("◔", Color::Yellow),
        Status::InReview => ("◕", Color::LightGreen),
        Status::Done => ("●", Color::Green),
        Status::Closed => ("⊘", DIM),
    };
    Span::styled(format!("{symbol:<STATUS$}"), color)
}

fn word(status: ProgramStatus) -> &'static str {
    match status {
        ProgramStatus::Idle => "idle",
        ProgramStatus::Working => "working",
        ProgramStatus::Blocked => "asks",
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

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;

    use super::super::app::tests::app;
    use super::*;
    use crate::tui::app::Input;

    const SCREEN: Rect = Rect { x: 0, y: 0, width: 120, height: 20 };

    fn drawn(app: &App) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(SCREEN.width, SCREEN.height)).unwrap();
        terminal.draw(|screen| draw(screen, app, 0)).unwrap();
        terminal.backend().buffer().clone()
    }

    /// Where `text` starts on the screen.
    fn find(buffer: &Buffer, text: &str) -> Option<(u16, u16)> {
        (0..SCREEN.height).find_map(|y| {
            let row: Vec<&str> = (0..SCREEN.width).map(|x| buffer[(x, y)].symbol()).collect();
            let at = row.concat().find(text)?;
            let x = row.iter().scan(0, |bytes, cell| Some(std::mem::replace(bytes, *bytes + cell.len()))).position(|start| start == at)?;
            Some((x as u16, y))
        })
    }

    #[test]
    fn each_row_shows_what_its_agent_asks_and_how_far_its_work_has_come() {
        let mut app = app();
        let long = app.lines.iter_mut().find(|line| line.id == "long").unwrap();
        long.agent.as_mut().unwrap().status.as_mut().unwrap().seen = true;
        app.update(Input::Tab(Tab::Agents));
        app.selected = Some("todo".into());
        let buffer = drawn(&app);
        let title_at = 1 + (AGENT + STATUS + 16) as u16;
        let row = |title: &str| {
            let reads = |y: u16| (0..title.len() as u16).map(|x| buffer[(title_at + x, y)].symbol()).collect::<String>() == title;
            let y = (0..SCREEN.height).find(|&y| reads(y)).unwrap();
            let [agent, status] = [1, 1 + AGENT as u16].map(|x| &buffer[(x, y)]);
            ((agent.symbol().to_owned(), agent.fg), (status.symbol().to_owned(), status.fg))
        };
        assert_eq!(row("work"), (("⠋".into(), WORKING), ("◔".into(), Color::Yellow)), "working: leave it");
        assert_eq!(row("short"), (("!".into(), BLOCKED), ("◕".into(), Color::LightGreen)), "done and unseen: look");
        assert_eq!(row("long"), (("!".into(), DIM), ("◔".into(), Color::Yellow)), "seen: later");
    }

    #[test]
    fn a_click_picks_the_work_under_it_or_opens_a_folded_column() {
        let mut app = app();
        app.update(Input::Tab(Tab::Works));
        let buffer = drawn(&app);
        let (x, y) = find(&buffer, "- todo").unwrap();
        assert_eq!(work_at(&app, SCREEN, x + 3, y).as_deref(), Some("todo"));
        let (x, y) = find(&buffer, "◕").unwrap();
        assert_eq!(work_at(&app, SCREEN, x, y).as_deref(), Some("short"), "the folded in-review column opens at its first Work");
        let (x, y) = find(&buffer, "●").unwrap();
        assert_eq!(work_at(&app, SCREEN, x, y), None, "the folded done column holds no Work");
    }
}
