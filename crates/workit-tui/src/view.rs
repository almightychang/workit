use std::num::NonZeroU16;

use jiff::Timestamp;
use ratatui::Frame as Screen;
use ratatui::buffer::CellDiffOption;
use ratatui::layout::{Constraint, Layout as Split, Margin, Position, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::symbols::scrollbar;
use ratatui::text::{Line as Text, Span, Text as Lines};
use ratatui::widgets::{
    Block, BorderType, Cell, Clear, Padding, Paragraph, Row, Scrollbar, ScrollbarOrientation, ScrollbarState, Table, TableState, Tabs, Wrap,
};
use workit_core::work::Status;
use workit_core::{AccountLimits, Limit, SandboxId, WorkId};
use workit_protocol::{Checks, Frame, Line, Thread, ThreadState, Usage, ordered};

use crate::app::{App, Attention, COLUMNS, Details, Front, Interaction, OPEN, Page, Tab, attention};
use crate::landing;
use crate::list::{self, List};
use crate::search::Search;
use crate::tree::graph;

pub(crate) const WAITING: Color = Color::Yellow;
const WORKING: Color = Color::Green;
pub(crate) const BLOCKED: Color = Color::Red;
pub(crate) const DIM: Color = Color::DarkGray;
const TARGET: Color = Color::Yellow;
const RULE: Color = Color::Indexed(237);
const FOLDED: u16 = 5;
const SIDEBAR: u16 = 24;

#[derive(Debug, Clone, PartialEq)]
pub enum Spot {
    Sandbox(SandboxId),
    NewShell,
}

struct Layout<'a> {
    panels: Vec<Panel<'a>>,
    folds: Vec<Fold<'a>>,
    limits: Option<Rect>,
}

struct Panel<'a> {
    list: &'static List,
    area: Rect,
    title: Text<'static>,
    lines: Vec<&'a Line>,
    selected: Option<usize>,
    above: u16,
    heights: Vec<u16>,
    status: Option<Status>,
}

struct Fold<'a> {
    area: Rect,
    status: Status,
    count: usize,
    first: Option<&'a Line>,
}

pub fn draw(screen: &mut Screen, app: &App, tick: usize) {
    match &app.front {
        Front::List => match app.page {
            Some(page) => draw_page_before_works(screen, app, page, tick),
            None => draw_lists(screen, app, tick),
        },
        Front::Search(search) => {
            draw_lists(screen, app, tick);
            draw_query(screen, search);
        }
        Front::Details(details) => {
            draw_lists(screen, app, tick);
            show_details(screen, app, details);
        }
        Front::Pausing(work) => {
            draw_lists(screen, app, tick);
            if let Some(line) = app.lines.iter().find(|line| &line.id == work) {
                ask_to_pause(screen, line);
            }
        }
        Front::Sandbox(inside) if inside.work.is_none() => draw_desk(screen, app, inside, tick),
        Front::Sandbox(inside) => draw_interacting(screen, app, inside, tick),
    }
}

fn draw_page_before_works(screen: &mut Screen, app: &App, page: Page, tick: usize) {
    let [head, body, foot] = areas(screen.area());
    draw_header(screen, app, tick, head);
    landing::draw(screen, app, page, body, foot);
}

fn draw_lists(screen: &mut Screen, app: &App, tick: usize) {
    let [head, body, foot] = areas(screen.area());
    draw_header(screen, app, tick, head);
    let layout = layout(app, body);
    for panel in &layout.panels {
        draw_panel(screen, app, panel, tick);
    }
    if let Some(area) = layout.limits {
        draw_limits(screen, app, area);
    }
    let target = app.moving().map(|(_, to)| to);
    for fold in &layout.folds {
        let border = if target == Some(fold.status) { TARGET } else { DIM };
        let block = Block::bordered().border_type(BorderType::Rounded).border_style(border);
        let text = vec![Text::from(progress(fold.status)), Text::raw(fold.count.to_string())];
        screen.render_widget(Paragraph::new(text).centered().block(block), fold.area);
    }
    screen.render_widget(footer(app), foot);
}

const QUERY: u16 = 2;

fn draw_query(screen: &mut Screen, search: &Search) {
    let [_, body, _] = areas(screen.area());
    let line = Rect { height: 1, ..body.inner(Margin::new(2, 1)) };
    let [mark, query] = Split::horizontal([Constraint::Length(2), Constraint::Fill(1)]).areas(line);
    let text = Text::raw(search.query.as_str());
    let end = text.width() as u16;
    let hidden = (end + 1).saturating_sub(query.width);
    screen.render_widget(Text::styled("/", bold(Color::Cyan)), mark);
    screen.render_widget(Paragraph::new(text).scroll((0, hidden)), query);
    screen.set_cursor_position(Position { x: query.x + end - hidden, y: query.y });
}

fn draw_desk(screen: &mut Screen, app: &App, desk: &Interaction, tick: usize) {
    let [head, _, foot] = areas(screen.area());
    draw_header(screen, app, tick, head);
    let block = Block::bordered().border_type(BorderType::Rounded).border_style(Style::new().fg(Color::Cyan)).title(" Desk ").title(scrolled(desk));
    if let Some(frame) = &desk.screen {
        paint(screen, frame, sandbox_area(app, screen.area()), desk.selection);
    }
    screen.render_widget(block, desk_area(screen.area()));
    screen.render_widget(Text::styled("[^Space ^]] back", DIM), foot);
}

fn desk_area(screen: Rect) -> Rect {
    let [head, _, foot] = areas(screen);
    Rect { y: head.bottom() + 1, height: foot.y.saturating_sub(head.bottom() + 1), ..head }
}

fn show_details(screen: &mut Screen, app: &App, details: &Details) {
    let Some(picked) = app.picked() else { return };
    let brief = app.picked_brief();
    let keys = if details.on_graph() { " [↑↓] pick  [Enter] go  [→] brief  [Tab] close " } else { " [↑↓] scroll  [←→] turn  [Tab] close " };
    let block = Block::bordered().border_type(BorderType::Rounded).border_style(Style::new().fg(Color::Blue)).title(named(picked));
    let area = screen.area().centered(Constraint::Percentage(85), Constraint::Percentage(85));
    let inner = block.inner(area);
    screen.render_widget(Clear, area);
    screen.render_widget(block.title_bottom(Text::styled(keys, DIM).right_aligned()), area);
    let [left, right] = Split::horizontal([Constraint::Percentage(40), Constraint::Fill(1)]).areas(inner);
    let facts = facts(picked, brief);
    let [top, bottom] = Split::vertical([Constraint::Length(facts.len() as u16), Constraint::Fill(1)]).areas(left.inner(Margin::new(1, 0)));
    screen.render_widget(Paragraph::new(facts), top);
    draw_graph(screen, app, details, bottom);
    draw_page(screen, details, brief, right);
}

fn pane(focused: bool) -> Block<'static> {
    Block::bordered().border_type(BorderType::Rounded).border_style(if focused { Color::Cyan } else { DIM })
}

fn facts(line: &Line, brief: Option<&workit_protocol::Brief>) -> Vec<Text<'static>> {
    let made = brief.map(|brief| format!("created {} · rev {}", brief.created, brief.revision));
    let agent = line.agent.iter().map(|agent| format!("agent {}", agent.sandbox));
    let shells = line.shells.iter().map(|shell| format!("shell {shell}"));
    let status = Text::from(vec![progress(line.status), Span::raw(format!(" {}  ", line.status)), Span::styled(line.project.clone(), Color::Magenta)]);
    let dim = made.into_iter().chain(agent).chain(shells).map(|fact| Text::styled(fact, DIM));
    [status].into_iter().chain(dim).chain(line.threads.iter().map(thread_line)).collect()
}

fn draw_graph(screen: &mut Screen, app: &App, details: &Details, area: Rect) {
    let block = pane(details.on_graph());
    let height = block.inner(area).height as usize;
    let mut lines = Vec::new();
    let mut picked = 0;
    let mut row = 0;
    for (name, nodes) in graph(&app.lines, &details.root) {
        lines.push(Text::styled(name, bold(Color::Magenta)));
        for node in nodes {
            let (here, lit) = (node.line.id == details.root, row == details.row);
            if lit {
                picked = lines.len();
            }
            let text = Text::from(vec![
                Span::styled(node.branches, if here { bold(Color::Cyan) } else { DIM.into() }),
                progress(node.line.status),
                Span::raw(" "),
                work_id(node.line),
                Span::raw(" "),
                Span::styled(node.line.title.clone(), if here { bold(Color::Cyan) } else { Style::new() }),
            ]);
            lines.push(if lit { text.patch_style(Modifier::REVERSED) } else { text });
            row += 1;
        }
        lines.push(Text::raw(""));
    }
    let top = picked.saturating_sub(height / 2).min(lines.len().saturating_sub(height));
    screen.render_widget(Paragraph::new(lines).scroll((top as u16, 0)).block(block), area);
}

fn draw_page(screen: &mut Screen, details: &Details, brief: Option<&workit_protocol::Brief>, area: Rect) {
    let block = pane(!details.on_graph()).padding(Padding::horizontal(1));
    let options = tui_markdown::Options::default().table_width(block.inner(area).width);
    let markdown = |text| tui_markdown::from_str_with_options(text, &options).lines;
    let page = brief.map_or_else(Vec::new, |brief| match details.document(brief) {
        None => markdown(&brief.body),
        Some(document) if document.name.ends_with(".md") => markdown(&document.text),
        Some(document) => document.text.lines().map(Text::raw).collect(),
    });
    let lines: Vec<Text> = brief.and_then(|brief| pages(details, brief)).into_iter().chain(page).collect();
    screen.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }).scroll((details.scroll, 0)).block(block), area);
}

fn pages(details: &Details, brief: &workit_protocol::Brief) -> Option<Text<'static>> {
    let documents = &brief.documents;
    let names = std::iter::once("brief").chain(documents.iter().map(|document| document.name.as_str()));
    let shown = |page: usize| if page == details.page() { Style::new().fg(Color::Blue).add_modifier(Modifier::BOLD) } else { Style::new().fg(DIM) };
    let spans = names.enumerate().flat_map(|(page, name)| [Span::styled(name.to_owned(), shown(page)), Span::raw("  ")]);
    (!documents.is_empty()).then(|| Text::from(spans.collect::<Vec<_>>()))
}

fn thread_line(thread: &Thread) -> Text<'static> {
    let (stands, color) = match thread.state {
        None => ("·", DIM),
        Some(ThreadState::Open) => ("○", Color::Green),
        Some(ThreadState::Merged) => ("⇡", Color::Magenta),
        Some(ThreadState::Closed) => ("⊘", DIM),
    };
    let after = match (thread.state, thread.checks) {
        (None, _) => vec![Span::styled("  not looked at yet", DIM)],
        (Some(ThreadState::Open), Some(_)) => vec![Span::raw("  CI"), seen(thread)],
        _ => Vec::new(),
    };
    Text::from([vec![Span::styled(format!("{stands} "), color), Span::styled(thread.reference.clone(), Color::Cyan)], after].concat())
}

fn ask_to_pause(screen: &mut Screen, line: &Line) {
    let question = Text::from("It is still working. Pause it?");
    let keys = Text::from(vec![Span::styled("[y] pause", bold(BLOCKED)), Span::raw("    "), Span::styled("[n] keep going", bold(WORKING))]);
    let area = screen.area().centered(Constraint::Length(question.width() as u16 + 6), Constraint::Length(6));
    let block = Block::bordered().border_type(BorderType::Rounded).border_style(Style::new().fg(WAITING)).title(named(line));
    let inside = block.inner(area).inner(Margin { horizontal: 2, vertical: 1 });
    screen.render_widget(Clear, area);
    screen.render_widget(block, area);
    let [ask, answer] = Split::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(inside);
    screen.render_widget(question, ask);
    screen.render_widget(keys, answer);
}

pub fn work_at(app: &App, area: Rect, column: u16, row: u16) -> Option<WorkId> {
    let [_, body, _] = areas(area);
    let at = Position { x: column, y: row };
    let layout = layout(app, body);
    let in_panel = layout.panels.iter().find_map(|panel| panel.line_at(at));
    let in_fold = || layout.folds.iter().find(|fold| fold.area.contains(at)).and_then(|fold| fold.first);
    in_panel.or_else(in_fold).map(|line| line.id.clone())
}

pub fn status_at(app: &App, area: Rect, column: u16, row: u16) -> Option<Status> {
    let [_, body, _] = areas(area);
    let at = Position { x: column, y: row };
    let layout = layout(app, body);
    let open = layout.panels.iter().filter(|panel| panel.area.contains(at)).find_map(|panel| panel.status);
    open.or_else(|| layout.folds.iter().find(|fold| fold.area.contains(at)).map(|fold| fold.status))
}

pub fn row_at(app: &App, area: Rect, column: u16, row: u16) -> Option<WorkId> {
    let [_, body, _] = areas(area);
    layout(app, body).panels.iter().find_map(|panel| panel.line_at(Position { x: column, y: row })).map(|line| line.id.clone())
}

fn areas(screen: Rect) -> [Rect; 3] {
    let inside = screen.inner(Margin { horizontal: 1, vertical: 0 });
    let one = Constraint::Length(1);
    let [head, _, body, _, foot] = Split::vertical([one, one, Constraint::Fill(1), one, one]).areas(inside);
    [head, body, foot]
}

pub fn sandbox_area(app: &App, screen: Rect) -> Rect {
    let area = if app.desk_focused() { desk_area(screen) } else { sandbox_box(app, screen) };
    area.inner(Margin { horizontal: 1, vertical: 1 })
}

fn sandbox_box(app: &App, screen: Rect) -> Rect {
    let side = if app.interaction().is_some_and(|inside| inside.work.is_some()) { SIDEBAR.min(screen.width) } else { 0 };
    Rect { x: screen.x + side, width: screen.width - side, height: screen.height.saturating_sub(1), ..screen }
}

fn sidebar(app: &App, screen: Rect) -> (Rect, Vec<(Rect, Spot)>) {
    let area = Rect { width: SIDEBAR.min(screen.width), height: screen.height.saturating_sub(1), ..screen };
    let inner = area.inner(Margin::new(1, 1));
    let sandboxes = app.sandboxes_in().into_iter().map(Spot::Sandbox);
    let spots = sandboxes.map(Some).chain([None, Some(Spot::NewShell)]);
    let rows = spots.zip(inner.y..inner.bottom()).filter_map(|(spot, y)| Some((Rect { y, height: 1, ..inner }, spot?)));
    (area, rows.collect())
}

pub fn spot_at(app: &App, screen: Rect, column: u16, row: u16) -> Option<Spot> {
    app.interaction()?.work.as_ref()?;
    let (_, rows) = sidebar(app, screen);
    rows.into_iter().find(|(row_area, _)| row_area.contains(Position { x: column, y: row })).map(|(_, spot)| spot)
}

fn layout<'a>(app: &'a App, body: Rect) -> Layout<'a> {
    let selected = app.search().map_or(&app.cursor, |search| &search.cursor).selected.as_ref();
    let panel = |list: &'static List, name: &str, icon: Option<Span<'static>>, lines: Vec<&'a Line>, area: Rect| {
        let mut panel = Panel::new(list, name, icon, lines, selected, area);
        let widths = list.widths(panel.rows());
        panel.heights = panel.lines.iter().map(|line| height(&list.cells(app, line, 0, &widths))).collect();
        panel
    };
    if let Some(search) = app.search() {
        let results = Panel { above: QUERY, ..panel(&list::SEARCH, "Search", None, search.results(&app.lines), body) };
        return Layout { panels: vec![results], folds: Vec::new(), limits: None };
    }
    match app.tab {
        Tab::Inbox => Layout { panels: vec![panel(&list::INBOX, "Inbox", None, app.inbox(), body)], folds: Vec::new(), limits: None },
        Tab::Agents => {
            let rows = limit_rows(app).len() as u16;
            let [limits, agents] = Split::vertical([Constraint::Length(rows + 2), Constraint::Fill(1)]).areas(body);
            Layout { panels: vec![panel(&list::AGENTS, "Agents", None, app.all(), agents)], folds: Vec::new(), limits: Some(limits) }
        }
        Tab::Works => {
            let wide = |at: usize| (app.first_open..app.first_open + OPEN).contains(&at);
            let widths = (0..COLUMNS.len()).map(|at| if wide(at) { Constraint::Fill(1) } else { Constraint::Length(FOLDED) });
            let areas = Split::horizontal(widths).spacing(1).split(body);
            let mut layout = Layout { panels: Vec::new(), folds: Vec::new(), limits: None };
            for (at, ((lines, status), area)) in app.columns().into_iter().zip(COLUMNS).zip(areas.iter()).enumerate() {
                if wide(at) {
                    let column = Panel { status: Some(status), ..panel(&list::WORKS, &status.to_string(), Some(progress(status)), lines, *area) };
                    layout.panels.push(column);
                } else {
                    layout.folds.push(Fold { area: *area, status, count: lines.len(), first: lines.first().copied() });
                }
            }
            layout
        }
    }
}

impl<'a> Panel<'a> {
    fn new(list: &'static List, name: &str, icon: Option<Span<'static>>, lines: Vec<&'a Line>, selected: Option<&WorkId>, area: Rect) -> Panel<'a> {
        let selected = lines.iter().position(|line| Some(&line.id) == selected);
        let heading = if selected.is_some() { bold(Color::Cyan) } else { bold(Color::Blue) };
        let mut title = vec![Span::raw(" ")];
        title.extend(icon.map(|icon| [icon, Span::raw(" ")]).into_iter().flatten());
        title.push(Span::styled(format!("{name} ({}) ", lines.len()), heading));
        let heights = vec![1; lines.len()];
        Panel { list, area, title: Text::from(title), above: 0, lines, selected, heights, status: None }
    }

    fn labelled(&self) -> bool {
        self.list.labelled() && !self.lines.is_empty()
    }

    fn table(&self) -> Rect {
        below(self.area.inner(Margin::new(1, 1)), self.above)
    }

    fn rows(&self) -> Rect {
        below(self.table(), u16::from(self.labelled()))
    }

    fn pitch(&self, at: usize) -> u16 {
        self.heights[at] + u16::from(self.list.ruled)
    }

    fn skip(&self) -> usize {
        let Some(selected) = self.selected else { return 0 };
        let room = self.rows().height + u16::from(self.list.ruled);
        let mut used = 0;
        (0..=selected).rev().take_while(|&at| {
            used += self.pitch(at);
            used <= room
        }).last().unwrap_or(selected)
    }

    fn tops(&self) -> impl Iterator<Item = (usize, u16)> + '_ {
        let rows = self.rows();
        (self.skip()..self.lines.len()).scan(rows.y, |top, at| {
            let this = *top;
            *top += self.pitch(at);
            Some((at, this))
        }).take_while(move |&(_, top)| top < rows.bottom())
    }

    fn line_at(&self, at: Position) -> Option<&'a Line> {
        if !self.rows().contains(at) {
            return None;
        }
        let (row, _) = self.tops().find(|&(row, top)| (top..top + self.heights[row]).contains(&at.y))?;
        Some(self.lines[row])
    }
}

fn height(cells: &[Lines]) -> u16 {
    cells.iter().map(Lines::height).max().unwrap_or(1) as u16
}

fn below(area: Rect, lines: u16) -> Rect {
    let lines = lines.min(area.height);
    Rect { y: area.y + lines, height: area.height - lines, ..area }
}

fn draw_panel(screen: &mut Screen, app: &App, panel: &Panel, tick: usize) {
    let moving = app.moving();
    let border = match moving {
        Some((_, to)) if panel.status == Some(to) => TARGET,
        _ if panel.selected.is_some() => Color::Cyan,
        _ => DIM,
    };
    let block = Block::bordered().border_type(BorderType::Rounded).border_style(border).title(panel.title.clone());
    let widths = panel.list.widths(panel.rows());
    let rows = panel.lines.iter().enumerate().map(|(at, line)| {
        Row::new(panel.list.cells(app, line, tick, &widths).into_iter().map(Cell::from)).height(panel.heights[at]).bottom_margin(u16::from(panel.list.ruled))
    });
    let mut table = Table::new(rows, panel.list.constraints())
        .row_highlight_style(match moving {
            Some(_) => Style::new().fg(DIM),
            None => Style::new().fg(Color::Black).bg(Color::Cyan).add_modifier(Modifier::BOLD),
        });
    if panel.labelled() {
        table = table.header(Row::new(panel.list.labels().map(Cell::from)).style(DIM));
    }
    screen.render_widget(block, panel.area);
    screen.render_stateful_widget(table, panel.table(), &mut TableState::new().with_offset(panel.skip()).with_selected(panel.selected));
    let rows = panel.rows();
    if panel.list.ruled {
        let rule = Text::styled("─".repeat(usize::from(rows.width)), RULE);
        for (at, top) in panel.tops().filter(|&(at, _)| at + 1 < panel.lines.len()) {
            let y = top + panel.heights[at];
            if y < rows.bottom() {
                screen.render_widget(rule.clone(), Rect { y, height: 1, ..rows });
            }
        }
    }
    let tall = (0..panel.lines.len()).map(|at| panel.pitch(at)).sum::<u16>() > rows.height + u16::from(panel.list.ruled);
    if tall {
        let mut scrolled = ScrollbarState::new(panel.lines.len().saturating_sub(usize::from(rows.height))).position(panel.skip());
        let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight).symbols(scrollbar::VERTICAL).begin_symbol(None).end_symbol(None);
        screen.render_stateful_widget(bar, Rect { y: rows.y, height: rows.height, ..panel.area }, &mut scrolled);
    }
    if panel.lines.is_empty() {
        screen.render_widget(Text::styled(panel.list.empty, DIM), panel.rows());
    }
}

fn draw_limits(screen: &mut Screen, app: &App, area: Rect) {
    let block = Block::bordered().border_type(BorderType::Rounded).border_style(DIM).title(Span::styled(" Usage ", bold(Color::Blue)));
    screen.render_widget(Paragraph::new(limit_rows(app)).block(block.padding(Padding::horizontal(1))), area);
}

fn limit_rows(app: &App) -> Vec<Text<'static>> {
    let accounts = &app.limits;
    let account_width = accounts.iter().map(|account| account.account.to_string().chars().count()).max().unwrap_or(0);
    let all = accounts.iter().filter_map(|account| account.limits.as_ref()).flatten();
    let name_width = all.map(|limit| limit.name.chars().count()).max().unwrap_or(0);
    let rows = accounts.iter().flat_map(|AccountLimits { account, limits }| {
        let used = match limits.as_deref() {
            None => vec![vec![Span::styled("unknown", DIM)]],
            Some([]) => vec![vec![Span::styled("no limits", DIM)]],
            Some(limits) => limits.iter().map(|limit| gauge(limit, app.at, name_width)).collect(),
        };
        let names = std::iter::once(account.to_string()).chain(std::iter::repeat(String::new()));
        names.zip(used).map(move |(name, used)| Text::from([vec![Span::raw(format!("{name:account_width$}  "))], used].concat()))
    });
    let rows: Vec<_> = rows.collect();
    if rows.is_empty() { vec![Text::styled("unknown", DIM)] } else { rows }
}

fn gauge(limit: &Limit, at: Timestamp, name_width: usize) -> Vec<Span<'static>> {
    const BAR: usize = 10;
    let full = (usize::from(limit.used.min(100)) * BAR + 50) / 100;
    let resets = limit.resets.map_or(String::new(), |resets| format!("resets in {}", until(resets.duration_since(at).as_secs().unsigned_abs())));
    vec![
        Span::raw(format!("{:name_width$}  ", limit.name)),
        Span::raw("█".repeat(full)),
        Span::styled("░".repeat(BAR - full), DIM),
        Span::raw(format!(" {:>3}%  ", limit.used)),
        Span::styled(resets, DIM),
    ]
}

fn until(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86_400, seconds % 86_400 / 3600, seconds % 3600 / 60);
    match (days, hours) {
        (0, 0) => format!("{minutes}m"),
        (0, _) => format!("{hours}h {minutes}m"),
        _ => format!("{days}d {hours}h"),
    }
}

pub(crate) fn work_id(line: &Line) -> Span<'static> {
    Span::styled(line.id.to_string(), DIM)
}

fn named(line: &Line) -> Text<'static> {
    Text::from(vec![Span::raw(" "), work_id(line), Span::raw(format!(" {} ", line.title))])
}

pub(crate) fn seen(thread: &Thread) -> Span<'static> {
    let (mark, color) = match (thread.state, thread.checks) {
        (Some(ThreadState::Merged), _) => ("⇡", Color::Magenta),
        (Some(ThreadState::Closed), _) => ("⊘", DIM),
        (_, Some(Checks::Failed)) => ("✗", Color::Red),
        (_, Some(Checks::Pending)) => ("⋯", Color::Yellow),
        (_, Some(Checks::Passed)) => ("✓", Color::Green),
        _ => return Span::raw(""),
    };
    Span::styled(format!(" {mark}"), color)
}

fn bold(color: Color) -> Style {
    Style::new().fg(color).add_modifier(Modifier::BOLD)
}

fn draw_header(screen: &mut Screen, app: &App, tick: usize, area: Rect) {
    let workspaces: Vec<&Usage> = app.lines.iter().filter_map(|line| line.workspace.as_ref()).collect();
    let total = |of: fn(&Usage) -> Option<u64>| bytes(workspaces.iter().filter_map(|workspace| of(workspace)).reduce(|a, b| a + b));
    let sandboxes: u16 = workspaces.iter().map(|workspace| workspace.sandboxes).sum();
    let status = Text::styled(format!("workspaces {}  sandboxes {sandboxes}  mem {}  disk {}", workspaces.len(), total(|w| w.memory), total(|w| w.disk)), DIM);
    let desk = Text::from(vec![icon(attention(app.desk.as_ref()), tick), Span::raw(" [Space] Desk")]);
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

pub(crate) fn bytes(bytes: Option<u64>) -> String {
    let Some(bytes) = bytes else { return "-".into() };
    let units = [("G", 1 << 30), ("M", 1 << 20), ("K", 1 << 10)];
    match units.into_iter().find(|(_, size)| bytes >= *size) {
        Some((unit, size)) if bytes < 10 * size => format!("{:.1}{unit}", bytes as f64 / size as f64),
        Some((unit, size)) => format!("{}{unit}", bytes / size),
        None => format!("{bytes}B"),
    }
}

pub(crate) fn icon(attention: Option<Attention>, tick: usize) -> Span<'static> {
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
    if app.search().is_some() {
        return Text::styled("[↑↓] pick  [Enter] go  [Esc] cancel", DIM);
    }
    let acts = app.acts().into_iter().map(|act| format!("[{}] {}", act.key(), act.name()));
    let keys: Vec<String> = acts.chain(["[Tab] details".into(), "[/] search".into(), "[q] quit".into()]).collect();
    Text::styled(keys.join("  "), DIM)
}

fn draw_interacting(screen: &mut Screen, app: &App, inside: &Interaction, tick: usize) {
    let frame_box = sandbox_box(app, screen.area());
    let foot = Rect { y: frame_box.bottom(), height: 1, ..screen.area() };
    if let Some(frame) = &inside.screen {
        paint(screen, frame, sandbox_area(app, screen.area()), inside.selection);
    }
    let (sandbox, line) = (&inside.sandbox, app.interacting_in());
    let is_agent = line.and_then(|line| line.agent.as_ref()).is_some_and(|agent| &agent.sandbox == sandbox);
    let name = if is_agent { " agent " } else { " shell " };
    let block = Block::bordered().border_type(BorderType::Rounded).title(Span::styled(name, Style::new().add_modifier(Modifier::BOLD))).title(scrolled(inside));
    screen.render_widget(block, frame_box);
    if let Some(line) = line {
        draw_sidebar(screen, app, inside, line, tick);
    }
    let named = match line {
        Some(line) => vec![work_id(line), Span::raw(format!("  {}  {sandbox}   ", line.title))],
        None => vec![Span::raw(format!("{sandbox}   "))],
    };
    let bar = Text::from([named, vec![Span::styled("[^Space ^]] back", DIM)]].concat());
    screen.render_widget(bar.style(Style::new().bg(Color::Rgb(22, 27, 34))), foot);
}

fn scrolled(inside: &Interaction) -> Text<'static> {
    let lines = inside.screen.as_ref().map_or(0, |frame| frame.scrolled);
    let back = (lines > 0).then(|| Span::styled(format!(" ↑{lines} "), bold(TARGET)));
    Text::from(back.into_iter().collect::<Vec<_>>()).right_aligned()
}

fn draw_sidebar(screen: &mut Screen, app: &App, inside: &Interaction, line: &Line, tick: usize) {
    let (area, rows) = sidebar(app, screen.area());
    let block = Block::bordered().border_type(BorderType::Rounded).border_style(DIM).title(Text::from(vec![Span::raw(" "), work_id(line), Span::raw(" ")]));
    screen.render_widget(block, area);
    let agent = line.agent.as_ref().map(|agent| &agent.sandbox);
    for (row, spot) in rows {
        let here = matches!(&spot, Spot::Sandbox(sandbox) if sandbox == &inside.sandbox);
        let text = match &spot {
            Spot::Sandbox(sandbox) if Some(sandbox) == agent => Text::from(vec![icon(attention(line.agent.as_ref()), tick), Span::raw(format!(" agent  {sandbox}"))]),
            Spot::Sandbox(sandbox) => Text::raw(format!("$ shell  {sandbox}")),
            Spot::NewShell => Text::styled("+ shell", DIM),
        };
        let style = if here { Style::new().bg(Color::Rgb(22, 27, 34)).add_modifier(Modifier::BOLD) } else { Style::new() };
        screen.render_widget(text.style(style), row);
    }
}

fn paint(screen: &mut Screen, frame: &Frame, area: Rect, selection: Option<((u16, u16), (u16, u16))>) {
    let selected = |x: u16, y: u16| {
        selection.is_some_and(|(from, to)| {
            let [first, last] = ordered(from, to);
            (first.1, first.0) <= (y, x) && (y, x) <= (last.1, last.0)
        })
    };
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
            (cell.inverse != selected(x, y), Modifier::REVERSED),
        ] {
            if on {
                style = style.add_modifier(modifier);
            }
        }
        let symbol = if cell.text.is_empty() { " " } else { cell.text.as_str() };
        let drawn = &mut buffer[(area.x + x, area.y + y)];
        drawn.set_style(style);
        match cell.link.and_then(|at| frame.links.get(usize::from(at))) {
            Some(uri) => {
                let wide = frame.cells.get(at + 1).is_some_and(|next| next.spacer);
                let width = NonZeroU16::MIN.saturating_add(u16::from(wide));
                drawn.set_symbol(&format!("\x1b]8;;{uri}\x1b\\{symbol}\x1b]8;;\x1b\\")).set_diff_option(CellDiffOption::ForcedWidth(width));
            }
            None => {
                drawn.set_symbol(symbol);
            }
        }
    }
    if let Some((x, y)) = frame.cursor.filter(|(x, y)| *x < area.width && *y < area.height) {
        screen.set_cursor_position(Position { x: area.x + x, y: area.y + y });
    }
}

pub(crate) fn progress(status: Status) -> Span<'static> {
    let (symbol, color) = match status {
        Status::Inbound => ("◌", DIM),
        Status::Queued => ("○", Color::White),
        Status::Processing => ("◔", Color::Yellow),
        Status::Outbound => ("◕", Color::LightGreen),
        Status::Done => ("●", Color::Green),
    };
    Span::styled(symbol, color)
}

#[cfg(test)]
mod tests {
    use workit_protocol::{Ask, Change, Notice, ProgramStatus, Reply};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;

    use crate::app::tests::{app, brief, line, related, showing};
    use super::*;
    use crate::app::Input;

    const SCREEN: Rect = Rect { x: 0, y: 0, width: 120, height: 20 };

    fn drawn(app: &App) -> Buffer {
        drawn_in(app, SCREEN)
    }

    fn drawn_in(app: &App, screen: Rect) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(screen.width, screen.height)).unwrap();
        terminal.draw(|screen| draw(screen, app, 0)).unwrap();
        terminal.backend().buffer().clone()
    }

    fn find(buffer: &Buffer, text: &str) -> Option<(u16, u16)> {
        (0..buffer.area.height).find_map(|y| {
            let row: Vec<&str> = (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect();
            let at = row.concat().find(text)?;
            let x = row.iter().scan(0, |bytes, cell| Some(std::mem::replace(bytes, *bytes + cell.len()))).position(|start| start == at)?;
            Some((x as u16, y))
        })
    }

    fn inbox() -> App {
        let mut app = app();
        let short = app.lines.iter_mut().find(|line| line.id == "short").unwrap();
        let failed = Change::Checks { from: Some(Checks::Pending), to: Some(Checks::Failed) };
        short.inbox.as_mut().unwrap().updates = vec![("https://github.com/o/r/pull/12".into(), failed), ("https://github.com/o/r/pull/12".into(), Change::Comments { added: 2 })];
        short.threads = vec![pull(12, ThreadState::Open, Some(Checks::Failed)), pull(3, ThreadState::Open, None)];
        app.update(Input::Tab(Tab::Inbox));
        app.cursor.selected = Some("short".into());
        app.last_lines.insert("x-short".into(), vec!["The store test races.".into(), "Shall I fix it?".into()]);
        app
    }

    fn watching(app: &mut App, id: &str, threads: Vec<Thread>) {
        app.lines.iter_mut().find(|line| line.id == id).unwrap().threads = threads;
    }

    fn pull(number: u64, state: ThreadState, checks: Option<Checks>) -> Thread {
        Thread { url: format!("https://github.com/o/r/pull/{number}"), reference: format!("o/r#{number}"), pull: true, number, title: None, state: Some(state), checks }
    }

    #[test]
    fn a_works_sandboxes_sit_left_of_the_one_a_person_interacts_with_and_are_clicked_to() {
        let mut app = app();
        app.lines.iter_mut().find(|line| line.id == "long").unwrap().shells = vec!["s1".into()];
        app.enter("s1".into(), Some("long".into()));
        let buffer = drawn(&app);
        let (_, agent) = find(&buffer, " agent  x-long").unwrap();
        let (x, shell) = find(&buffer, "$ shell  s1").unwrap();
        let (_, new) = find(&buffer, "+ shell").unwrap();
        assert_eq!((shell, new), (agent + 1, agent + 3));
        assert_eq!(spot_at(&app, SCREEN, x, agent), Some(Spot::Sandbox("x-long".into())));
        assert_eq!(spot_at(&app, SCREEN, x, new), Some(Spot::NewShell));
        assert_eq!(spot_at(&app, SCREEN, x, new - 1), None);
        assert_eq!(sandbox_area(&app, SCREEN).x, SIDEBAR + 1, "the shell sits inside its own box");
        assert!(find(&buffer, "╭ shell ").is_some());
    }

    #[test]
    fn the_agents_show_above_them_each_limit_of_each_account_or_that_they_are_unknown() {
        let mut app = app();
        app.update(Input::Tab(Tab::Agents));
        assert!(find(&drawn(&app), "unknown").is_some());

        let at = app.at;
        let limit = |name: &str, used, resets_in: Option<i64>| Limit { name: name.into(), used, resets: resets_in.map(|seconds| at + jiff::SignedDuration::from_secs(seconds)) };
        let of = |account: &str, limits| AccountLimits { account: account.parse().unwrap(), limits };
        app.limits = vec![
            of("claude", Some(vec![limit("7d", 82, Some(2 * 86_400 + 14 * 3600 + 59)), limit("Fable 7d", 44, None)])),
            of("work", None),
            of("codex", Some(vec![limit("5h", 3, Some(42 * 60))])),
        ];
        let buffer = drawn(&app);
        let (left, top) = find(&buffer, "claude  7d        ████████░░  82%  resets in 2d 14h").unwrap();
        assert_eq!(find(&buffer, "        Fable 7d  ████░░░░░░  44%"), Some((left, top + 1)));
        assert_eq!(find(&buffer, "work    unknown"), Some((left, top + 2)));
        assert_eq!(find(&buffer, "codex   5h        ░░░░░░░░░░   3%  resets in 42m"), Some((left, top + 3)));
        assert!(find(&buffer, "Agents (").is_some_and(|(_, y)| y > top + 3), "the Agents sit under them");
    }

    fn row(buffer: &Buffer, y: u16) -> String {
        (0..buffer.area.width).map(|x| buffer[(x, y)].symbol()).collect()
    }

    #[test]
    fn a_work_shows_how_its_threads_stand_under_its_project_in_every_view() {
        let mut app = inbox();
        app.lines.iter_mut().find(|line| line.id == "long").unwrap().project = "proj".into();
        watching(&mut app, "long", vec![pull(12, ThreadState::Open, Some(Checks::Failed)), pull(13, ThreadState::Merged, None)]);
        for tab in [Tab::Inbox, Tab::Works, Tab::Agents] {
            app.update(Input::Tab(tab));
            app.cursor.selected = None;
            let buffer = drawn(&app);
            let (x, y) = find(&buffer, "proj").unwrap();
            assert_eq!(find(&buffer, "#12 ✗  #13 ⇡"), Some((x, y + 1)), "{tab:?}");
            assert!(!row(&buffer, y).contains("#12"), "{tab:?}: the title's row holds no marks");
            if tab == Tab::Inbox {
                assert!(!buffer[(x, y + 1)].modifier.contains(Modifier::BOLD), "an unseen row's marks are not bold");
            }
        }
    }

    #[test]
    fn marks_wider_than_the_project_column_go_on_whole_to_the_next_line() {
        let mut app = inbox();
        let threads = vec![pull(12, ThreadState::Open, Some(Checks::Failed)), pull(13, ThreadState::Merged, None), pull(1400, ThreadState::Open, Some(Checks::Passed)), pull(15, ThreadState::Open, None)];
        app.lines.iter_mut().find(|line| line.id == "long").unwrap().project = "proj".into();
        watching(&mut app, "long", threads);
        let buffer = drawn(&app);
        let (x, y) = find(&buffer, "proj").unwrap();
        assert_eq!(find(&buffer, "#12 ✗  #13 ⇡"), Some((x, y + 1)));
        assert_eq!(find(&buffer, "#1400 ✓  #15"), Some((x, y + 2)));
        assert_eq!(work_at(&app, SCREEN, x, y + 2).as_ref().map(WorkId::as_str), Some("long"), "the row is as tall as its marks");
    }

    #[test]
    fn a_work_without_threads_keeps_its_row_one_line_high() {
        let mut app = app();
        app.update(Input::Tab(Tab::Works));
        let buffer = drawn(&app);
        let [(_, work), (_, long)] = ["p work", "p long"].map(|name| find(&buffer, name).unwrap());
        assert_eq!(work.abs_diff(long), 1);
    }

    #[test]
    fn details_show_where_the_work_stands_its_threads_and_its_body_rendered() {
        let mut app = inbox();
        watching(&mut app, "short", vec![pull(12, ThreadState::Open, Some(Checks::Failed)), pull(13, ThreadState::Merged, Some(Checks::Failed))]);
        let brief = workit_protocol::Brief { revision: 3, created: "2026-12-16".into(), body: "## Plan\n\n- **one** step".into(), documents: Vec::new() };
        showing(&mut app, "short", brief);
        let buffer = drawn(&app);
        assert!(find(&buffer, "created 2026-12-16 · rev 3").is_some());
        assert!(find(&buffer, "○ o/r#12  CI ✗").is_some());
        assert!(find(&buffer, "⇡ o/r#13").is_some() && find(&buffer, "o/r#13  CI").is_none(), "CI stopped being read at the merge");
        assert!(find(&buffer, "## Plan").is_some(), "a heading keeps its marks, styled");
        assert!(find(&buffer, "• one step").is_some() || find(&buffer, "- one step").is_some(), "emphasis loses its stars");
        assert!(find(&buffer, "**").is_none());
    }

    #[test]
    fn details_name_the_documents_and_show_the_one_turned_to() {
        let mut app = inbox();
        showing(&mut app, "short", brief(&["report.md", "repro.sh"]));
        let buffer = drawn(&app);
        assert!(find(&buffer, "brief  report.md  repro.sh").is_some());
        app.update(Input::Turn(1));
        assert!(find(&drawn(&app), "[←→] turn").is_some());
        let body = |buffer: &Buffer| find(buffer, "body").is_some();
        assert!(body(&drawn(&app)));
        app.update(Input::Turn(2));
        let buffer = drawn(&app);
        assert!(!body(&buffer), "a document in place of the brief's body");
        assert!(find(&buffer, "created 2026-12-16").is_some(), "where the Work stands stays beside every page");
    }

    #[test]
    fn details_keep_where_a_work_stands_above_its_graph_and_its_page_beside_them() {
        let mut app = related();
        showing(&mut app, "todo", workit_protocol::Brief { body: "todo's brief".into(), ..brief(&[]) });
        let buffer = drawn(&app);
        let (left, facts) = find(&buffer, "queued  p").unwrap();
        let (_, history) = find(&buffer, "History").unwrap();
        let (_, dependencies) = find(&buffer, "Dependencies").unwrap();
        let (right, page) = find(&buffer, "todo's brief").unwrap();
        assert!(facts < history && history < dependencies, "facts above the graph, History before Dependencies");
        assert!(right > left && page < history, "the brief beside them");
        assert!(find(&buffer, "[↑↓] pick  [Enter] go  [→] brief").is_some());

        app.update(Input::Pick(1));
        let buffer = drawn(&app);
        assert!(find(&buffer, "later later ").is_some(), "the box is titled with the picked Work");
        assert!(find(&buffer, "todo's brief").is_none(), "another Work's brief waits for its own");
        assert!(find(&buffer, "└▶○ todo todo").is_some(), "the Work the details are centred on stays marked");
    }

    #[test]
    fn the_selected_inbox_row_opens_to_what_a_person_needs_to_act() {
        let app = inbox();
        let buffer = drawn(&app);
        let (x, y) = find(&buffer, "o/r#12  CI ✗ · 2 comments").unwrap();
        assert_eq!(find(&buffer, "│ The store test races."), Some((x, y + 1)));
        assert_eq!(find(&buffer, "│ Shall I fix it?"), Some((x, y + 2)));

        let (_, long) = find(&buffer, "long").unwrap();
        assert!(long > y + 2, "the next row comes after the opened one");
        assert_eq!(work_at(&app, SCREEN, x, y + 2).as_ref().map(WorkId::as_str), Some("short"));
        assert_eq!(work_at(&app, SCREEN, x, long).as_ref().map(WorkId::as_str), Some("long"));
    }

    #[test]
    fn an_acknowledged_finish_shows_the_works_it_unblocked() {
        let mut app = inbox();
        let short = app.lines.iter_mut().find(|line| line.id == "short").unwrap();
        short.agent = None;
        let notice = short.inbox.as_mut().unwrap();
        notice.finished = true;
        notice.updates = vec![("https://github.com/o/r/pull/3".into(), Change::State { from: ThreadState::Open, to: ThreadState::Merged })];
        app.lines.iter_mut().find(|line| line.id == "todo").unwrap().blocked_by = vec!["short".into()];
        let buffer = drawn(&app);
        let (x, y) = find(&buffer, "o/r#3  ⇡ merged → done").unwrap();
        assert_eq!(find(&buffer, "unblocked  todo todo"), Some((x, y + 1)));
    }

    #[test]
    fn each_row_shows_what_its_agent_asks_and_how_far_its_work_has_come() {
        let mut app = app();
        let long = app.lines.iter_mut().find(|line| line.id == "long").unwrap();
        long.agent.as_mut().and_then(|agent| agent.status.as_mut()).unwrap().seen = true;
        app.update(Input::Tab(Tab::Agents));
        app.cursor.selected = Some("todo".into());
        let buffer = drawn(&app);
        let first = find(&buffer, "│").unwrap().0 + 1;
        let [status_at, title_at] = [first + 2, first + 27];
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
    fn an_inbox_row_marks_only_a_working_agent() {
        let mut app = app();
        for line in &mut app.lines {
            line.title = format!("{} title", line.id);
        }
        let work = app.lines.iter_mut().find(|line| line.id == "work").unwrap();
        work.inbox = Some(Notice { ago: 0, finished: false, updates: Vec::new() });
        app.update(Input::Tab(Tab::Inbox));
        app.cursor.selected = None;
        let buffer = drawn(&app);
        let row = |title: &str| {
            let (_, y) = find(&buffer, title).unwrap();
            let first = find(&buffer, "│").unwrap().0 + 1;
            buffer[(first, y)].symbol().to_owned()
        };
        assert_eq!(row("work title"), "⠋", "news on a Work whose agent works on it");
        assert_eq!(row("short title"), " ");
        assert_eq!(row("long title"), " ");
    }

    #[test]
    fn every_view_shows_a_works_id_before_its_title_and_cuts_the_title_first() {
        const NARROW: Rect = Rect { x: 0, y: 0, width: 80, height: 30 };
        let title = "a title far longer than any column of the board could ever hold";
        let mut app = inbox();
        let long = app.lines.iter_mut().find(|line| line.id == "long").unwrap();
        (long.id, long.title, long.derives_from) = ("l0ng42".into(), title.into(), vec!["work".into()]);
        let shows = |app: &App, view: &str| {
            let buffer = drawn_in(app, NARROW);
            let (x, y) = find(&buffer, "l0ng42").unwrap_or_else(|| panic!("{view} shows no id"));
            assert_eq!(buffer[(x, y)].fg, DIM, "{view}");
            assert!(find(&buffer, "a title").is_some_and(|(_, at)| at == y), "{view}: the title follows on its row");
            assert!(find(&buffer, title).is_none(), "{view}: the title is cut, not the id");
        };
        for tab in [Tab::Inbox, Tab::Works, Tab::Agents] {
            app.update(Input::Tab(tab));
            app.cursor.selected = None;
            shows(&app, &format!("{tab:?}"));
        }
        let brief = workit_protocol::Brief { revision: 1, created: "2026-12-16".into(), body: String::new(), documents: Vec::new() };
        showing(&mut app, "l0ng42", brief);
        shows(&app, "details");
        let buffer = drawn_in(&app, NARROW);
        assert!(find(&buffer, "└▶◔ l0ng42 a title").is_some(), "the Work it derives from gathered into it");
        assert!(find(&buffer, "┌ ◔ work work").is_some(), "the Work it derives from");
    }

    #[test]
    fn every_inbox_row_stays_open_with_a_rule_under_it() {
        let mut app = inbox();
        app.last_lines.insert("x-long".into(), vec!["Which name?".into()]);
        let buffer = drawn(&app);
        let (x, long) = find(&buffer, "long ").unwrap();
        assert_eq!(find(&buffer, "│ Which name?").map(|(_, y)| y), Some(long + 1), "open though not selected");
        assert_eq!(buffer[(x, long - 1)].symbol(), "─", "a rule parts it from the row above");
        assert_eq!(buffer[(x, long - 1)].fg, RULE);

        assert_eq!(work_at(&app, SCREEN, x, long + 1), Some("long".into()));
        assert_eq!(work_at(&app, SCREEN, x, long - 1), None, "the rule is no row");
    }

    #[test]
    fn a_click_picks_the_work_under_it_or_opens_a_folded_column() {
        let mut app = app();
        app.update(Input::Tab(Tab::Works));
        let buffer = drawn(&app);
        let (x, y) = find(&buffer, "p todo").unwrap();
        assert_eq!(work_at(&app, SCREEN, x + 3, y).as_ref().map(WorkId::as_str), Some("todo"));
        let (x, y) = find(&buffer, "◕").unwrap();
        assert_eq!(work_at(&app, SCREEN, x, y).as_ref().map(WorkId::as_str), Some("short"), "the folded outbound column opens at its first Work");
        let (x, y) = find(&buffer, "●").unwrap();
        assert_eq!(work_at(&app, SCREEN, x, y), None, "the folded done column holds no Work");
    }

    #[test]
    fn a_list_longer_than_its_box_scrolls_to_the_selection() {
        let mut app = app();
        app.lines = (10..40).map(|at| line(&format!("w{at}"), Status::Processing, Some((ProgramStatus::Done, 100 - at)))).collect();
        app.cursor.selected = Some("w39".into());
        let buffer = drawn(&app);
        assert!(find(&buffer, "w39").is_some(), "the selected Work is in sight");
        assert!(find(&buffer, "w10").is_none());
        assert!(find(&buffer, "█").is_some(), "a scrollbar shows where the list is");
    }

    #[test]
    fn a_works_column_open_or_folded_holds_its_status() {
        let mut app = app();
        app.update(Input::Tab(Tab::Works));
        let buffer = drawn(&app);
        let (x, y) = find(&buffer, "p todo").unwrap();
        let todo = app.lines.iter().find(|line| line.id == "todo").unwrap().status;
        assert_eq!(status_at(&app, SCREEN, x, y), Some(todo));
        let (x, y) = find(&buffer, "◕").unwrap();
        assert_eq!(status_at(&app, SCREEN, x, y), Some(Status::Outbound), "a folded column");
        app.update(Input::Tab(Tab::Inbox));
        assert_eq!(status_at(&app, SCREEN, x, y), None, "only the Works tab has columns");
    }

    #[test]
    fn the_search_shows_what_it_found_under_its_query_and_a_click_is_on_a_result() {
        let mut app = inbox();
        app.update(Input::Search);
        app.update(Input::Write("병목 dex".into()));
        app.receive(Ask::Search { query: "병목 dex".into() }, Reply::Found(vec!["short".into(), "todo".into()]));
        let buffer = drawn(&app);
        assert!(find(&buffer, "╭ Search (2) ").is_some());
        let (x, query) = find(&buffer, "/ 병").unwrap();
        let (short_x, short) = find(&buffer, "◕ short").unwrap();
        assert!(find(&buffer, "○ todo").is_some() && find(&buffer, "◔ long").is_none());
        assert!(find(&buffer, "[↑↓] pick  [Enter] go  [Esc] cancel").is_some());
        assert_eq!(short, query + 2);
        assert_eq!(work_at(&app, SCREEN, short_x, short).as_ref().map(WorkId::as_str), Some("short"));
        assert_eq!(work_at(&app, SCREEN, x, query), None, "the query is no result");

        app.receive(Ask::Search { query: "병목 dex".into() }, Reply::Found(Vec::new()));
        assert!(find(&drawn(&app), "No Work matches.").is_some());
    }

    #[test]
    fn a_query_longer_than_its_line_keeps_its_end_and_the_cursor_in_sight() {
        let cursor = |app: &App| {
            let mut terminal = Terminal::new(TestBackend::new(40, 12)).unwrap();
            terminal.draw(|screen| draw(screen, app, 0)).unwrap();
            let at = terminal.get_cursor_position().unwrap();
            (at, terminal.backend().buffer().clone())
        };
        let mut app = app();
        app.update(Input::Search);
        app.update(Input::Write("병목".into()));
        let (at, buffer) = cursor(&app);
        let (x, y) = find(&buffer, "/ 병").unwrap();
        assert_eq!((at.x, at.y), (x + 6, y), "a wide letter takes two cells");

        app.update(Input::Write(" https://github.com/owner/name/pull/123".into()));
        let (at, buffer) = cursor(&app);
        let (end, _) = find(&buffer, "pull/123").unwrap();
        assert_eq!((at.x, at.y), (end + 8, y));
        assert!(at.x < 38, "inside the box");
    }

    #[test]
    fn the_column_a_dragged_work_would_move_to_is_lit() {
        let mut app = app();
        app.update(Input::Tab(Tab::Works));
        let corner = |app: &App, name: &str| {
            let buffer = drawn(app);
            let (x, y) = find(&buffer, name).unwrap();
            let left = (0..x).rev().find(|&x| buffer[(x, y)].symbol() == "╭").unwrap();
            buffer[(left, y)].fg
        };
        app.update(Input::Click { work: "todo".into(), at: std::time::Instant::now(), on_row: true });
        app.update(Input::Hover(Some(Status::Processing)));
        assert_eq!(corner(&app, "processing"), TARGET);
        app.update(Input::Drop(None));
        assert_ne!(corner(&app, "processing"), TARGET, "let go, nothing is lit");
    }
}
