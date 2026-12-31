//! The lists of Works: what each shows of a Work, in columns of its own.

use ratatui::layout::{Alignment, Constraint, Layout as Split, Rect};
use ratatui::style::Color;
use ratatui::text::{Line as Text, Span, Text as Lines};
use workit_core::WorkId;
use workit_protocol::{Change, Checks, Line, Notice, ThreadState};

use crate::app::{App, Attention, attention};
use crate::view::{DIM, bytes, icon, progress, seen, work_id};

/// A list of Works, drawn as a table.
pub(crate) struct List {
    columns: &'static [Column],
    /// What it says while it holds no Work.
    pub empty: &'static str,
    /// Whether a thin rule parts each row from the next.
    pub ruled: bool,
}

struct Column {
    width: Constraint,
    label: &'static str,
    align: Alignment,
    cell: fn(&Row) -> Lines<'static>,
}

/// A Work as one column shows it.
struct Row<'a> {
    app: &'a App,
    line: &'a Line,
    tick: usize,
    /// How wide the column is.
    width: u16,
}

pub(crate) static INBOX: List = List {
    columns: &[
        left(1, "", |row| if attention(row.line.agent.as_ref()) == Some(Attention::Leave) { agent(row) } else { Lines::default() }),
        left(2, "", |row| Lines::raw(row.line.inbox.as_ref().map_or("", about))),
        ID,
        PROJECT,
        fill(|row| Lines::from([vec![Text::raw(row.line.title.clone())], details(row.app, row.line)].concat())),
        right(4, "", |row| Lines::styled(row.line.inbox.as_ref().map_or(String::new(), |notice| ago(notice.ago)), DIM)),
    ],
    empty: "Nothing needs you.",
    ruled: true,
};

/// One status's Works; how many there are is in its title.
pub(crate) static WORKS: List = List {
    columns: &[AGENT, ID, fill(|row| above_marks(Text::from(vec![project(row.line), Span::raw(format!(" {}", row.line.title))]), row))],
    empty: "",
    ruled: false,
};

pub(crate) static AGENTS: List = List {
    columns: &[
        AGENT,
        STATUS,
        ID,
        PROJECT,
        TITLE,
        left(11, "account", |row| Lines::raw(row.line.agent.as_ref().map_or("-".into(), |agent| agent.account.to_string()))),
        right(3, "sbx", |row| Lines::raw(row.line.workspace.as_ref().map_or(0, |workspace| workspace.sandboxes).to_string())),
        right(5, "up", |row| Lines::raw(row.line.agent.as_ref().map_or("-".into(), |agent| ago(agent.running)))),
        right(5, "cpu", |row| Lines::raw(row.line.workspace.as_ref().and_then(|workspace| workspace.cpu).map_or("-".into(), |cpu| format!("{cpu}%")))),
        right(6, "mem", |row| Lines::raw(bytes(row.line.workspace.as_ref().and_then(|workspace| workspace.memory)))),
        right(6, "disk", |row| Lines::raw(bytes(row.line.workspace.as_ref().and_then(|workspace| workspace.disk)))),
    ],
    empty: "No Work has a workspace.",
    ruled: false,
};

pub(crate) static SEARCH: List = List { columns: &[STATUS, ID, PROJECT, TITLE], empty: "No Work matches.", ruled: false };

const AGENT: Column = left(1, "", agent);
const STATUS: Column = left(1, "", |row| progress(row.line.status).into());
const ID: Column = left(WorkId::LEN as u16, "", |row| work_id(row.line).into());
const PROJECT: Column = left(15, "", |row| above_marks(project(row.line).into(), row));
const TITLE: Column = fill(|row| Text::raw(row.line.title.clone()).into());

const fn left(width: u16, label: &'static str, cell: fn(&Row) -> Lines<'static>) -> Column {
    Column { width: Constraint::Length(width), label, align: Alignment::Left, cell }
}

const fn right(width: u16, label: &'static str, cell: fn(&Row) -> Lines<'static>) -> Column {
    Column { width: Constraint::Length(width), label, align: Alignment::Right, cell }
}

/// The column that takes what room the others leave.
const fn fill(cell: fn(&Row) -> Lines<'static>) -> Column {
    Column { width: Constraint::Fill(1), label: "", align: Alignment::Left, cell }
}

impl List {
    pub fn constraints(&self) -> impl Iterator<Item = Constraint> {
        self.columns.iter().map(|column| column.width)
    }

    /// How wide each column is where the rows go in `rows`.
    pub fn widths(&self, rows: Rect) -> Vec<u16> {
        Split::horizontal(self.constraints()).spacing(1).split(rows).iter().map(|column| column.width).collect()
    }

    pub fn labelled(&self) -> bool {
        self.columns.iter().any(|column| !column.label.is_empty())
    }

    pub fn labels(&self) -> impl Iterator<Item = Lines<'static>> {
        self.columns.iter().map(|column| Lines::raw(column.label).alignment(column.align))
    }

    /// The Work's cells, in columns of these widths.
    pub fn cells(&self, app: &App, line: &Line, tick: usize, widths: &[u16]) -> Vec<Lines<'static>> {
        self.columns.iter().zip(widths).map(|(column, &width)| (column.cell)(&Row { app, line, tick, width }).alignment(column.align)).collect()
    }
}

fn agent(row: &Row) -> Lines<'static> {
    icon(attention(row.line.agent.as_ref()), row.tick).into()
}

fn project(line: &Line) -> Span<'static> {
    Span::styled(line.project.clone(), Color::Magenta)
}

/// `head`, and under it the threads the Work watches.
fn above_marks(head: Text<'static>, row: &Row) -> Lines<'static> {
    Lines::from([vec![head], marks(row.line, row.width)].concat())
}

/// The threads a Work watches as marks, laid in lines no wider than
/// `width`; a mark is never split across two.
fn marks(line: &Line, width: u16) -> Vec<Text<'static>> {
    let mut lines: Vec<Text<'static>> = Vec::new();
    for thread in &line.threads {
        let mark = Text::from(vec![Span::styled(format!("#{}", thread.number), Color::Cyan), seen(thread)]);
        match lines.last_mut() {
            Some(last) if last.width() + 2 + mark.width() <= usize::from(width) => last.spans.extend([Span::raw("  ")].into_iter().chain(mark.spans)),
            _ => lines.push(mark),
        }
    }
    lines
}

/// What a person needs, under each Work in the Inbox, to check its news:
/// what changed on its threads, then what its agent last said or the Works
/// its finish unblocked.
fn details(app: &App, line: &Line) -> Vec<Text<'static>> {
    let Some(notice) = &line.inbox else { return Vec::new() };
    let done = notice.finished.then(|| Span::raw(" → done"));
    let updates = threads(&notice.updates).into_iter().map(|(thread, changes)| {
        let reference = line.threads.iter().find(|watched| watched.url == thread).map_or(thread, |watched| &watched.reference);
        Text::from([vec![Span::styled(format!("{reference}  "), Color::Cyan)], news(&changes), done.clone().into_iter().collect()].concat())
    });
    let middle: Vec<Text<'static>> = match (notice.finished, &line.agent) {
        (true, _) => app
            .unblocked_by(&line.id)
            .into_iter()
            .map(|freed| Text::from(vec![Span::styled("unblocked  ", DIM), work_id(freed), Span::raw(format!(" {}", freed.title))]))
            .collect(),
        (false, None) => vec![Text::styled("its agent stopped", DIM)],
        (false, Some(agent)) => {
            app.last_lines.get(&agent.sandbox).into_iter().flatten().map(|line| Text::styled(format!("│ {line}"), DIM)).collect()
        }
    };
    updates.chain(middle).collect()
}

/// What the news is about: the agent's work, or the forge's finish.
fn about(notice: &Notice) -> &'static str {
    if notice.finished { "🔔" } else { "🤖" }
}

/// Each thread's address and what changed on it, in the order they came.
fn threads(updates: &[(String, Change)]) -> Vec<(&str, Vec<&Change>)> {
    let mut threads: Vec<(&str, Vec<&Change>)> = Vec::new();
    for (thread, change) in updates {
        match threads.iter_mut().find(|(seen, _)| seen == thread) {
            Some((_, changes)) => changes.push(change),
            None => threads.push((thread, vec![change])),
        }
    }
    threads
}

/// What changed on a thread, marked as the threads' lines mark it.
fn news(changes: &[&Change]) -> Vec<Span<'static>> {
    let comments: u32 = changes.iter().map(|change| if let Change::Comments { added } = change { *added } else { 0 }).sum();
    let mut news: Vec<Span<'static>> = changes
        .iter()
        .filter_map(|change| match change {
            Change::State { to: ThreadState::Merged, .. } => Some(Span::styled("⇡ merged", Color::Magenta)),
            Change::State { to: ThreadState::Closed, .. } => Some(Span::styled("⊘ closed", DIM)),
            Change::State { to: ThreadState::Open, .. } => Some(Span::styled("○ reopened", Color::Green)),
            Change::Checks { to: Some(Checks::Failed), .. } => Some(Span::styled("CI ✗", Color::Red)),
            _ => None,
        })
        .collect();
    news.dedup();
    if comments > 0 {
        news.push(Span::raw(if comments == 1 { "1 comment".into() } else { format!("{comments} comments") }));
    }
    let apart = news.len().saturating_sub(1);
    news.into_iter().enumerate().flat_map(|(at, span)| [Some(span), (at < apart).then(|| Span::styled(" · ", DIM))]).flatten().collect()
}

fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m", seconds / 60),
        _ => format!("{}h", seconds / 3600),
    }
}
