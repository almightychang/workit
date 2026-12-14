//! What the TUI shows and what a person's keys and clicks ask of it. Nothing
//! here draws or talks to the server: `update` returns what to ask.

use std::time::{Duration, Instant};

use workit_protocol::{Frame, Line, ProgramStatus};

/// Two clicks on one Work this close together open it.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// The statuses the board shows; the rest are agents' business, through the CLI.
pub const BOARD: [&str; 3] = ["to-do", "in-progress", "in-review"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Agents,
    Board,
}

#[derive(Debug, PartialEq)]
pub enum Input {
    Up,
    Down,
    Left,
    Right,
    Tab(Tab),
    NextTab,
    Open,
    Quit,
    Click { work: String, at: Instant },
    /// A key or paste for the attached sandbox, already encoded.
    Type(Vec<u8>),
    Detach,
}

/// What the TUI asks the server for, or does, after an input.
#[derive(Debug, PartialEq)]
pub enum Effect {
    Launch(String),
    Type { sandbox: String, bytes: Vec<u8> },
    Quit,
}

pub struct App {
    pub lines: Vec<Line>,
    pub tab: Tab,
    pub selected: Option<String>,
    /// The sandbox whose screen fills the TUI, and its last frame.
    pub attached: Option<String>,
    pub screen: Option<Frame>,
    pub notice: Option<String>,
    last_click: Option<(String, Instant)>,
}

impl App {
    pub fn new() -> App {
        App { lines: Vec::new(), tab: Tab::Agents, selected: None, attached: None, screen: None, notice: None, last_click: None }
    }

    /// Works whose agent waits for a person, longest waiting first.
    pub fn attention(&self) -> Vec<&Line> {
        let mut waiting: Vec<&Line> = self.lines.iter().filter(|line| is_waiting(line)).collect();
        waiting.sort_by_key(|line| agent_status(line).map(|(_, seconds)| u64::MAX - seconds));
        waiting
    }

    /// Works holding a workspace, those with a running agent first.
    pub fn all(&self) -> Vec<&Line> {
        let mut all: Vec<&Line> = self.lines.iter().filter(|line| line.workspace.is_some()).collect();
        all.sort_by_key(|line| line.agent.is_none());
        all
    }

    /// The board's columns, Works with a running agent on top.
    pub fn columns(&self) -> Vec<Vec<&Line>> {
        let column = |status: &str| {
            let mut works: Vec<&Line> = self.lines.iter().filter(|line| line.status == status).collect();
            works.sort_by_key(|line| line.agent.is_none());
            works
        };
        BOARD.map(column).into()
    }

    pub fn selected_line(&self) -> Option<&Line> {
        self.selected.as_ref().and_then(|id| self.lines.iter().find(|line| &line.id == id))
    }

    pub fn update(&mut self, input: Input) -> Vec<Effect> {
        self.notice = None;
        match input {
            Input::Up => self.step_vertical(-1),
            Input::Down => self.step_vertical(1),
            Input::Left => self.step_column(-1),
            Input::Right => self.step_column(1),
            Input::Tab(tab) => self.show_tab(tab),
            Input::NextTab => self.show_tab(if self.tab == Tab::Agents { Tab::Board } else { Tab::Agents }),
            Input::Open => return self.open(),
            Input::Quit => return vec![Effect::Quit],
            Input::Click { work, at } => {
                let twice = self.last_click.as_ref().is_some_and(|(last, then)| last == &work && at - *then < DOUBLE_CLICK);
                self.selected = Some(work.clone());
                self.last_click = if twice { None } else { Some((work, at)) };
                if twice {
                    return self.open();
                }
            }
            Input::Type(bytes) => {
                return self.attached.clone().map(|sandbox| Effect::Type { sandbox, bytes }).into_iter().collect();
            }
            Input::Detach => (self.attached, self.screen) = (None, None),
        }
        Vec::new()
    }

    /// Takes the server's latest Works, keeping the selection on one shown.
    pub fn show(&mut self, lines: Vec<Line>) {
        self.lines = lines;
        self.step_vertical(0);
    }

    fn show_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.step_vertical(0);
    }

    /// Attaches to the selected Work's agent, or delegates the Work.
    fn open(&mut self) -> Vec<Effect> {
        let Some(line) = self.selected_line() else { return Vec::new() };
        match &line.agent {
            Some(agent) => {
                self.attached = Some(agent.sandbox.clone());
                Vec::new()
            }
            None => vec![Effect::Launch(line.id.clone())],
        }
    }

    fn step_vertical(&mut self, by: isize) {
        let list: Vec<&Line> = match self.tab {
            Tab::Agents => {
                let attention = self.attention();
                let rest: Vec<&Line> = self.all().into_iter().filter(|line| !attention.contains(line)).collect();
                attention.into_iter().chain(rest).collect()
            }
            Tab::Board => {
                let columns = self.columns();
                let at = self.column_of_selected(&columns).unwrap_or(0);
                columns.into_iter().nth(at).unwrap_or_default()
            }
        };
        self.selected = step(&list, self.selected.as_deref(), by);
    }

    fn step_column(&mut self, by: isize) {
        if self.tab != Tab::Board {
            return;
        }
        let columns = self.columns();
        let from = self.column_of_selected(&columns);
        let row = from.and_then(|at| columns[at].iter().position(|line| Some(&line.id) == self.selected.as_ref())).unwrap_or(0);
        let mut at = from.map_or(0, |at| at as isize + by);
        while (0..columns.len() as isize).contains(&at) && columns[at as usize].is_empty() {
            at += by;
        }
        if let Some(column) = usize::try_from(at).ok().and_then(|at| columns.get(at)) {
            self.selected = column.get(row.min(column.len() - 1)).map(|line| line.id.clone());
        }
    }

    fn column_of_selected(&self, columns: &[Vec<&Line>]) -> Option<usize> {
        columns.iter().position(|column| column.iter().any(|line| Some(&line.id) == self.selected.as_ref()))
    }
}

fn is_waiting(line: &Line) -> bool {
    agent_status(line).is_some_and(|(status, _)| status != ProgramStatus::Working)
}

pub fn agent_status(line: &Line) -> Option<(ProgramStatus, u64)> {
    line.agent.as_ref().and_then(|agent| agent.status)
}

/// The id `by` places from `from` in `list`, staying inside it.
fn step(list: &[&Line], from: Option<&str>, by: isize) -> Option<String> {
    let at = from.and_then(|id| list.iter().position(|line| line.id == id));
    let to = match at {
        Some(at) => (at as isize + by).clamp(0, list.len() as isize - 1),
        None => 0,
    };
    list.get(usize::try_from(to).ok()?).map(|line| line.id.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use workit_protocol::{Agent, Workspace};

    fn line(id: &str, status: &str, agent: Option<(ProgramStatus, u64)>) -> Line {
        let workspace = agent.map(|_| Workspace { sandboxes: 1, cpu: None, memory: None, disk: None });
        let agent = agent.map(|status| Agent { sandbox: format!("x-{id}"), program: "claude".into(), running: 0, status: Some(status) });
        Line { id: id.into(), project: None, status: status.into(), title: id.into(), blocked: false, workspace, agent }
    }

    fn app() -> App {
        let mut app = App::new();
        app.lines = vec![
            line("work", "in-progress", Some((ProgramStatus::Working, 5))),
            line("short", "in-review", Some((ProgramStatus::Done, 30))),
            line("long", "in-progress", Some((ProgramStatus::Blocked, 600))),
            line("todo", "to-do", None),
            line("later", "backlog", None),
        ];
        app
    }

    #[test]
    fn attention_holds_waiting_agents_longest_first_and_moving_down_continues_into_the_rest() {
        let mut app = app();
        let ids: Vec<&str> = app.attention().iter().map(|line| line.id.as_str()).collect();
        assert_eq!(ids, ["long", "short"]);
        let mut seen = Vec::new();
        for _ in 0..4 {
            app.update(Input::Down);
            seen.push(app.selected.clone().unwrap());
        }
        assert_eq!(seen, ["long", "short", "work", "work"], "a Work shown twice is passed once");
    }

    #[test]
    fn the_board_leaves_out_backlog_and_moves_across_columns_past_empty_ones() {
        let mut app = app();
        app.tab = Tab::Board;
        app.lines.retain(|line| line.status != "in-progress");
        app.selected = Some("todo".into());
        app.update(Input::Right);
        assert_eq!(app.selected.as_deref(), Some("short"));
        assert!(app.columns().iter().flatten().all(|line| line.id != "later"));
    }

    #[test]
    fn opening_attaches_to_an_agent_and_delegates_a_work_without_one() {
        let mut app = app();
        app.selected = Some("todo".into());
        assert_eq!(app.update(Input::Open), [Effect::Launch("todo".into())]);
        app.selected = Some("long".into());
        assert_eq!(app.update(Input::Open), []);
        assert_eq!(app.attached.as_deref(), Some("x-long"));
    }

    #[test]
    fn a_second_click_on_the_same_work_soon_after_opens_it() {
        let mut app = app();
        let at = Instant::now();
        assert_eq!(app.update(Input::Click { work: "todo".into(), at }), []);
        assert_eq!(app.update(Input::Click { work: "todo".into(), at: at + Duration::from_millis(200) }), [Effect::Launch("todo".into())]);
        app.update(Input::Click { work: "todo".into(), at: at + Duration::from_secs(5) });
        assert_eq!(app.update(Input::Click { work: "short".into(), at: at + Duration::from_millis(5100) }), []);
    }
}
