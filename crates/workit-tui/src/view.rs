//! Draws the TUI. Where each Work's row lands is worked out once, in
//! `layout`, so drawing and clicking agree.

use ratatui::Frame as Screen;
use ratatui::layout::{Constraint, Layout as Split, Margin, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::scrollbar;
use ratatui::text::{Line as Text, Span};
use ratatui::widgets::{
    Block, BorderType, Cell, Clear, Padding, Paragraph, Row, Scrollbar, ScrollbarOrientation, ScrollbarState, Table, TableState, Tabs, Wrap,
};
use workit_core::work::Status;
use workit_protocol::{Frame, Line, ProgramStatus, Workspace};

use crate::app::{App, Attention, COLUMNS, Details, Entry, OPEN, Tab, attention, attention_of, entries, report};
use crate::tree::{Earlier, lineage};

const WAITING: Color = Color::Yellow;
const WORKING: Color = Color::Green;
const BLOCKED: Color = Color::Red;
const DIM: Color = Color::DarkGray;
/// The width of a folded Works column, which shows its icon and count.
const FOLDED: u16 = 5;

/// Where each list of Works goes, so drawing and clicking agree.
struct Layout<'a> {
    panels: Vec<Panel<'a>>,
    /// Folded Works columns, each opening at its first Work when clicked.
    folds: Vec<Fold<'a>>,
}

/// A box of Works drawn as a table, scrolled to keep the selected one in
/// sight and lit when it holds it.
struct Panel<'a> {
    area: Rect,
    title: Text<'static>,
    lines: Vec<&'a Line>,
    /// Where the selected Work is among `lines`, if it is there.
    selected: Option<usize>,
    /// Whether the table's first line names its columns.
    labels: bool,
}

/// A folded Works column: its status icon and how many Works it holds.
struct Fold<'a> {
    area: Rect,
    status: Status,
    count: usize,
    first: Option<&'a Line>,
}

/// Draws the app; `tick` counts tenths of a second and moves the icons.
pub fn draw(screen: &mut Screen, app: &App, tick: usize) {
    if app.attached.is_some() && !app.desk_focused() {
        draw_attached(screen, app);
        return;
    }
    let [head, body, foot] = areas(screen.area());
    draw_header(screen, app, tick, head);
    if app.desk_focused() {
        draw_desk(screen, app);
        return;
    }
    let layout = layout(app, body);
    for panel in &layout.panels {
        draw_panel(screen, app.tab, panel, tick);
    }
    for fold in &layout.folds {
        let block = Block::bordered().border_type(BorderType::Rounded).border_style(DIM);
        let text = vec![Text::from(progress(fold.status)), Text::raw(fold.count.to_string())];
        screen.render_widget(Paragraph::new(text).centered().block(block), fold.area);
    }
    screen.render_widget(footer(app), foot);
    if let Some(details) = &app.details {
        show_details(screen, app, details);
    }
    if let Some(line) = app.pausing.as_ref().and_then(|id| app.lines.iter().find(|line| &line.id == id)) {
        ask_to_pause(screen, line);
    }
    if let Some((line, at)) = app.choosing.as_ref().and_then(|(id, at)| Some((app.lines.iter().find(|line| &line.id == id)?, *at))) {
        ask_where(screen, line, at);
    }
}

/// Asks in the middle of the screen where to enter the Work: its agent, one
/// of its shells, or a new shell.
fn ask_where(screen: &mut Screen, line: &Line, at: usize) {
    let entries = entries(line);
    let at = at.min(entries.len() - 1);
    let rows: Vec<Text> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let label = match entry {
                Entry::Agent if line.agent.is_some() || line.conversation => "🤖 agent".into(),
                Entry::Agent => "🤖 new agent".into(),
                Entry::Shell(sandbox) => format!("💻 {sandbox}"),
                Entry::NewShell => "💻 new shell".into(),
            };
            let marker = if index == at { "▸" } else { " " };
            let row = Text::raw(format!("{marker} {label}"));
            if index == at { row.style(lit()) } else { row }
        })
        .collect();
    let title = Text::styled(line.title.as_str(), Style::new().add_modifier(Modifier::BOLD));
    let place = match &line.project {
        Some(project) => format!(" {project}/{} ", line.id),
        None => format!(" {} ", line.id),
    };
    let keys = Text::styled(" [↑↓] choose  [Enter] go  [Esc] cancel ", DIM).centered();
    let widest = rows.iter().map(Text::width).chain([title.width(), keys.width(), place.len()]).max().unwrap_or(0) as u16;
    let padding = Padding { left: 4, right: 4, top: 1, bottom: 1 };
    let area = screen.area().centered(
        Constraint::Length((widest + padding.left + padding.right + 2).min(screen.area().width)),
        Constraint::Length(rows.len() as u16 + 2 + padding.top + padding.bottom + 2),
    );
    let block = Block::bordered().border_type(BorderType::Rounded).border_style(Style::new().fg(Color::Cyan)).title(place).title_bottom(keys).padding(padding);
    let text = [vec![title, Text::raw("")], rows].concat();
    screen.render_widget(Clear, area);
    screen.render_widget(Paragraph::new(text).block(block), area);
}

/// How the selected row or button stands out.
fn lit() -> Style {
    Style::new().fg(Color::Black).bg(Color::Cyan).add_modifier(Modifier::BOLD)
}

/// The Desk, in place of the list, as a view of its own.
fn draw_desk(screen: &mut Screen, app: &App) {
    let area = desk_area(screen.area());
    let keys = Text::styled(" [^Space] back ", DIM).right_aligned();
    let block = Block::bordered().border_type(BorderType::Rounded).border_style(Style::new().fg(Color::Cyan)).title(" Desk ").title(keys);
    if let Some(frame) = &app.screen {
        paint(screen, frame, sandbox_area(app, screen.area()));
    }
    screen.render_widget(block, area);
}

/// Everything under the header.
fn desk_area(screen: Rect) -> Rect {
    let [head, _, _] = areas(screen);
    Rect { y: head.bottom() + 1, height: screen.bottom().saturating_sub(head.bottom() + 1), ..head }
}

/// The selected Work's history and dependencies, then its ticket, over most
/// of the screen.
fn show_details(screen: &mut Screen, app: &App, details: &Details) {
    let area = screen.area().centered(Constraint::Percentage(85), Constraint::Percentage(85));
    let title = app.selected_line().map(|line| format!(" {} ", line.title)).unwrap_or_default();
    let keys = Text::styled(" [↑↓] scroll  [Tab] close ", DIM).right_aligned();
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
                Span::raw(" "),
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
    let title = format!(" {} ", line.title);
    let area = screen.area().centered(Constraint::Length(question.width() as u16 + 6), Constraint::Length(6));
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
    let in_panel = layout.panels.iter().find_map(|panel| panel.line_at(at));
    let in_fold = || layout.folds.iter().find(|fold| fold.area.contains(at)).and_then(|fold| fold.first);
    in_panel.or_else(in_fold).map(|line| line.id.clone())
}

/// The header, the list and the footer, with room around and between them.
fn areas(screen: Rect) -> [Rect; 3] {
    let inside = screen.inner(Margin { horizontal: 1, vertical: 0 });
    let one = Constraint::Length(1);
    let [head, _, body, _, foot] = Split::vertical([one, one, Constraint::Fill(1), one, one]).areas(inside);
    [head, body, foot]
}

/// Where the attached sandbox's screen is drawn: inside the Desk's box, or
/// all but the bottom line for a Work's agent.
pub fn sandbox_area(app: &App, screen: Rect) -> Rect {
    if app.desk_focused() {
        return desk_area(screen).inner(Margin { horizontal: 1, vertical: 1 });
    }
    Rect { height: screen.height.saturating_sub(1), ..screen }
}

fn layout<'a>(app: &'a App, body: Rect) -> Layout<'a> {
    let panel = |name: &str, icon: Option<Span<'static>>, lines: Vec<&'a Line>, area: Rect| {
        Panel::new(name, icon, lines, app.selected.as_deref(), app.tab == Tab::Agents, area)
    };
    match app.tab {
        Tab::Inbox => Layout { panels: vec![panel("Inbox", None, app.inbox(), body)], folds: Vec::new() },
        Tab::Agents => Layout { panels: vec![panel("Agents", None, app.all(), body)], folds: Vec::new() },
        Tab::Works => {
            let wide = |at: usize| (app.first_open..app.first_open + OPEN).contains(&at);
            let widths = (0..COLUMNS.len()).map(|at| if wide(at) { Constraint::Fill(1) } else { Constraint::Length(FOLDED) });
            let areas = Split::horizontal(widths).spacing(1).split(body);
            let mut layout = Layout { panels: Vec::new(), folds: Vec::new() };
            for (at, ((lines, status), area)) in app.columns().into_iter().zip(COLUMNS).zip(areas.iter()).enumerate() {
                if wide(at) {
                    layout.panels.push(panel(&status.to_string(), Some(progress(status)), lines, *area));
                } else {
                    layout.folds.push(Fold { area: *area, status, count: lines.len(), first: lines.first().copied() });
                }
            }
            layout
        }
    }
}

impl<'a> Panel<'a> {
    fn new(name: &str, icon: Option<Span<'static>>, lines: Vec<&'a Line>, selected: Option<&str>, labelled: bool, area: Rect) -> Panel<'a> {
        let selected = lines.iter().position(|line| Some(line.id.as_str()) == selected);
        let heading = if selected.is_some() { bold(Color::Cyan) } else { bold(Color::Blue) };
        let mut title = vec![Span::raw(" ")];
        title.extend(icon.map(|icon| [icon, Span::raw(" ")]).into_iter().flatten());
        title.push(Span::styled(format!("{name} ({}) ", lines.len()), heading));
        Panel { area, title: Text::from(title), labels: labelled && !lines.is_empty(), lines, selected }
    }

    /// Where the rows go: inside the border, under the labels.
    fn rows(&self) -> Rect {
        let inside = self.area.inner(Margin::new(1, 1));
        let top = u16::from(self.labels);
        Rect { y: inside.y + top, height: inside.height.saturating_sub(top), ..inside }
    }

    /// How many Works are scrolled out of sight above: the selected one sits
    /// at the bottom once it would fall below.
    fn skip(&self) -> usize {
        (self.selected.unwrap_or(0) + 1).saturating_sub(usize::from(self.rows().height))
    }

    fn line_at(&self, at: Position) -> Option<&'a Line> {
        let rows = self.rows();
        rows.contains(at).then(|| self.lines.get(self.skip() + usize::from(at.y - rows.y)).copied()).flatten()
    }
}

/// A panel's box and its table, the view's columns, the selected row lit.
fn draw_panel(screen: &mut Screen, tab: Tab, panel: &Panel, tick: usize) {
    let border = if panel.selected.is_some() { Color::Cyan } else { DIM };
    let block = Block::bordered().border_type(BorderType::Rounded).border_style(border).title(panel.title.clone());
    let fields = fields(tab);
    let rows = panel.lines.iter().map(|line| Row::new(cells(tab, line, tick)));
    let mut table = Table::new(rows, fields.iter().map(|field| field.0))
        .block(block)
        .row_highlight_style(lit());
    if panel.labels {
        table = table.header(Row::new(fields.iter().map(|(_, label)| Cell::from(label.clone()))).style(DIM));
    }
    screen.render_stateful_widget(table, panel.area, &mut TableState::new().with_selected(panel.selected));
    let rows = panel.rows();
    if panel.lines.len() > usize::from(rows.height) {
        let mut scrolled = ScrollbarState::new(panel.lines.len() - usize::from(rows.height)).position(panel.skip());
        let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight).symbols(scrollbar::VERTICAL).begin_symbol(None).end_symbol(None);
        screen.render_stateful_widget(bar, Rect { y: rows.y, height: rows.height, ..panel.area }, &mut scrolled);
    }
    if panel.lines.is_empty() && tab != Tab::Works {
        let empty = if tab == Tab::Inbox { "Nothing needs you." } else { "No Work has a workspace." };
        screen.render_widget(Text::styled(empty, DIM), panel.rows());
    }
}

/// Each column of a view's table: its width, and its label.
fn fields(tab: Tab) -> Vec<(Constraint, Text<'static>)> {
    let left = |width: u16, label: &'static str| (Constraint::Length(width), Text::raw(label));
    let right = |width: u16, label: &'static str| (Constraint::Length(width), Text::raw(label).right_aligned());
    let title = (Constraint::Fill(1), Text::default());
    let work = [left(1, ""), left(1, ""), left(15, ""), title];
    match tab {
        Tab::Works => vec![left(1, ""), (Constraint::Fill(1), Text::default())],
        Tab::Inbox => [work.to_vec(), vec![right(15, "")]].concat(),
        Tab::Agents => [work.to_vec(), vec![left(8, "agent"), right(3, "sbx"), right(5, "up"), right(5, "cpu"), right(6, "mem"), right(6, "disk")]].concat(),
    }
}

/// A Work's cells in a view's table, as `fields` lays them out.
fn cells(tab: Tab, line: &Line, tick: usize) -> Vec<Cell<'static>> {
    let agent = icon(attention(line), tick);
    let work = || [agent.clone().into(), progress(line.status).into(), Span::styled(project(line).to_owned(), Color::Magenta).into(), Cell::from(line.title.clone())];
    match tab {
        Tab::Works => vec![agent.clone().into(), Text::from(vec![Span::styled(format!("{} ", project(line)), Color::Magenta), Span::raw(line.title.clone())]).into()],
        Tab::Inbox => {
            let (state, color) = match report(line) {
                Some(report) if report.status == ProgramStatus::Working => ("working".to_owned(), WORKING),
                Some(report) => (format!("{} {}", word(report.status), ago(report.ago)), WAITING),
                None => ("starting".to_owned(), DIM),
            };
            [work().to_vec(), vec![Text::styled(state, color).right_aligned().into()]].concat()
        }
        Tab::Agents => {
            let (agent, workspace) = (line.agent.as_ref(), line.workspace.as_ref());
            let right = |text: String| Cell::from(Text::raw(text).right_aligned());
            [
                work().to_vec(),
                vec![
                    Cell::from(agent.map_or("-".into(), |agent| agent.program.clone())),
                    right(workspace.map_or(0, |workspace| workspace.sandboxes).to_string()),
                    right(agent.map_or("-".into(), |agent| ago(agent.running))),
                    right(workspace.and_then(|workspace| workspace.cpu).map_or("-".into(), |cpu| format!("{cpu}%"))),
                    right(bytes(workspace.and_then(|workspace| workspace.memory))),
                    right(bytes(workspace.and_then(|workspace| workspace.disk))),
                ],
            ]
            .concat()
        }
    }
}

fn bold(color: Color) -> Style {
    Style::new().fg(color).add_modifier(Modifier::BOLD)
}

/// The views as tabs, then the Desk and what the workspaces take.
fn draw_header(screen: &mut Screen, app: &App, tick: usize, area: Rect) {
    let workspaces: Vec<&Workspace> = app.lines.iter().filter_map(|line| line.workspace.as_ref()).collect();
    let total = |of: fn(&Workspace) -> Option<u64>| bytes(workspaces.iter().filter_map(|workspace| of(workspace)).reduce(|a, b| a + b));
    let sandboxes: u16 = workspaces.iter().map(|workspace| workspace.sandboxes).sum();
    let status = Text::styled(format!("workspaces {}  sandboxes {sandboxes}  mem {}  disk {}", workspaces.len(), total(|w| w.memory), total(|w| w.disk)), DIM);
    let desk = Text::from(vec![icon(attention_of(app.desk.as_ref()), tick), Span::raw(" [Space] Desk")]);
    let inbox = Text::from(vec![Span::raw("[1] Inbox "), Span::styled(app.inbox().len().to_string(), WAITING)]);
    let titles = [desk, inbox, Text::raw("[2] Works"), Text::raw("[3] Agents")];
    let tabs_width = titles.iter().map(|title| title.width() as u16 + 4).sum();
    let selected = if app.desk_focused() { Some(0) } else { [Tab::Inbox, Tab::Works, Tab::Agents].iter().position(|tab| *tab == app.tab).map(|at| at + 1) };
    let tabs = Tabs::new(titles)
        .select(selected)
        .style(DIM)
        .highlight_style(Style::new().fg(Color::Reset).add_modifier(Modifier::BOLD | Modifier::UNDERLINED))
        .divider("  ");
    let [name, tabs_area, status_area] = Split::horizontal([Constraint::Length(7), Constraint::Length(tabs_width), Constraint::Fill(1)]).areas(area);
    screen.render_widget(Text::styled("workit", Style::new().add_modifier(Modifier::BOLD)), name);
    screen.render_widget(tabs, tabs_area);
    if status.width() <= usize::from(status_area.width) {
        screen.render_widget(status.right_aligned(), status_area);
    }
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
    Span::styled(symbol, style)
}

fn footer(app: &App) -> Text<'static> {
    if let Some(notice) = &app.notice {
        return Text::styled(notice.clone(), BLOCKED);
    }
    let keys = match app.selected_line() {
        Some(line) => {
            let enter = if app.tab == Tab::Inbox { "[Enter] attach" } else { "[Enter] open" };
            let more = if line.agent.is_some() { "  [d] pause" } else if line.workspace.is_some() { "  [x] release" } else { "" };
            format!("{enter}{more}  ")
        }
        None => String::new(),
    };
    Text::styled(format!("{keys}[Tab] details  [q] quit"), DIM)
}

fn draw_attached(screen: &mut Screen, app: &App) {
    let body = sandbox_area(app, screen.area());
    let foot = Rect { y: body.bottom(), height: 1, ..screen.area() };
    if let Some(frame) = &app.screen {
        paint(screen, frame, body);
    }
    let attached = app.attached.as_ref();
    let agent_of = |line: &&Line| line.agent.as_ref().map(|agent| &agent.sandbox) == attached;
    let shell_of = |line: &&Line| line.shells.iter().any(|shell| Some(shell) == attached);
    let sandbox = attached.cloned().unwrap_or_default();
    let title = match app.lines.iter().find(|line| agent_of(line) || shell_of(line)) {
        Some(line) if agent_of(&line) => format!("🤖 {}  {}  {sandbox}", line.id, line.title),
        Some(line) => format!("💻 {}  {}  {sandbox}", line.id, line.title),
        None => sandbox,
    };
    let bar = Text::from(vec![Span::raw(format!("{title}   ")), Span::styled("[^Space] back", DIM)]);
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
    Span::styled(symbol, color)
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

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;

    use crate::app::tests::{app, line};
    use super::*;
    use crate::app::Input;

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
        let first = find(&buffer, "│").unwrap().0 + 1;
        let [status_at, title_at] = [first + 2, first + 20];
        let row = |title: &str| {
            let reads = |y: u16| (0..title.len() as u16).map(|x| buffer[(title_at + x, y)].symbol()).collect::<String>() == title;
            let y = (0..SCREEN.height).find(|&y| reads(y)).unwrap();
            let [agent, status] = [first, status_at].map(|x| &buffer[(x, y)]);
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

    #[test]
    fn a_list_longer_than_its_box_scrolls_to_the_selection() {
        let mut app = app();
        app.lines = (10..40).map(|at| line(&format!("w{at}"), Status::InProgress, Some((ProgramStatus::Done, 100 - at)))).collect();
        app.selected = Some("w39".into());
        let buffer = drawn(&app);
        assert!(find(&buffer, "w39").is_some(), "the selected Work is in sight");
        assert!(find(&buffer, "w10").is_none());
        assert!(find(&buffer, "█").is_some(), "a scrollbar shows where the list is");
    }
}
