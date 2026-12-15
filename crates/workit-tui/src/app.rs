//! What the TUI shows and what a person's keys and clicks ask of it. Nothing
//! here draws or talks to the server: `update` returns what to ask.

use std::time::{Duration, Instant};

use workit_core::work::Status;
use workit_protocol::{Agent, Frame, Line, Mouse, Overview, ProgramStatus, Report};

/// Two clicks on one Work this close together open it.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// The statuses the Works view shows; the rest are agents' business, through the CLI.
pub const COLUMNS: [Status; 5] = [Status::Backlog, Status::ToDo, Status::InProgress, Status::InReview, Status::Done];
/// How many Works columns open at once; the rest fold.
pub const OPEN: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Inbox,
    Works,
    Agents,
}

/// Where a person enters a Work: its agent, one of their shells, or a new
/// shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Agent,
    Shell(String),
    NewShell,
}

/// A Work's entries as a person picks from them: its agent, its shells,
/// then a new shell.
pub fn entries(line: &Line) -> Vec<Entry> {
    let shells = line.shells.iter().cloned().map(Entry::Shell);
    std::iter::once(Entry::Agent).chain(shells).chain([Entry::NewShell]).collect()
}

#[derive(Debug, PartialEq)]
pub enum Input {
    Up,
    Down,
    Left,
    Right,
    Tab(Tab),
    /// Shows the selected Work's ticket.
    Details,
    /// Moves the ticket up or down by lines.
    Scroll(i16),
    Close,
    Open,
    Pause,
    /// Brings up the Desk over the TUI.
    Desk,
    Release,
    /// The answer to a question the app asked.
    Answer(bool),
    Quit,
    Click { work: String, at: Instant },
    /// A key or paste for the attached sandbox, already encoded.
    Type(Vec<u8>),
    /// The mouse on the attached sandbox's screen.
    Mouse(Mouse),
    Detach,
}

/// What the TUI asks the server for, or does, after an input.
#[derive(Debug, PartialEq)]
pub enum Effect {
    Launch(String),
    LaunchDesk,
    OpenShell(String),
    /// Fetches the Work's ticket for the details.
    Show(String),
    Stop(String),
    /// Drops the Work's workspace, keeping its branch.
    Release(String),
    Type { sandbox: String, bytes: Vec<u8> },
    Mouse { sandbox: String, mouse: Mouse },
    Quit,
}

/// A Work's ticket, and how far down its details are scrolled.
#[derive(Debug, PartialEq)]
pub struct Details {
    pub ticket: String,
    pub scroll: u16,
}

#[derive(Default)]
pub struct App {
    pub lines: Vec<Line>,
    /// The Desk's agent, while it runs.
    pub desk: Option<Agent>,
    /// Asked the server to start the Desk, and has not seen it run since.
    desk_asked: bool,
    pub tab: Tab,
    pub selected: Option<String>,
    /// The sandbox whose screen fills the TUI, a Work's agent or the Desk,
    /// and its last frame.
    pub attached: Option<String>,
    pub screen: Option<Frame>,
    pub notice: Option<String>,
    /// The Work whose working agent waits for a yes before it is paused.
    pub pausing: Option<String>,
    /// The Work a person is entering, and the place in its entries picked so
    /// far.
    pub choosing: Option<(String, usize)>,
    /// The selected Work's details, shown over the list.
    pub details: Option<Details>,
    /// The first of the open Works columns, moved only when the selection
    /// leaves them.
    pub first_open: usize,
    last_click: Option<(String, Instant)>,
}

impl App {
    /// Works whose agent waits for a person, unseen first, then longest waiting.
    pub fn inbox(&self) -> Vec<&Line> {
        let mut waiting: Vec<&Line> = self.lines.iter().filter(|line| matches!(attention(line), Some(Attention::Look | Attention::Later))).collect();
        waiting.sort_by_key(|line| report(line).map(|report| (report.seen, u64::MAX - report.ago)));
        waiting
    }

    /// Works holding a workspace, those with a running agent first.
    pub fn all(&self) -> Vec<&Line> {
        let mut all: Vec<&Line> = self.lines.iter().filter(|line| line.workspace.is_some()).collect();
        all.sort_by_key(|line| line.agent.is_none());
        all
    }

    /// The Works view's columns, Works with a running agent on top.
    pub fn columns(&self) -> Vec<Vec<&Line>> {
        let column = |status: Status| {
            let mut works: Vec<&Line> = self.lines.iter().filter(|line| line.status == status).collect();
            works.sort_by_key(|line| line.agent.is_none());
            works
        };
        COLUMNS.map(column).into()
    }

    /// The Works column holding the selected Work.
    pub fn active_column(&self) -> Option<usize> {
        self.column_of_selected(&self.columns())
    }

    pub fn selected_line(&self) -> Option<&Line> {
        self.selected.as_ref().and_then(|id| self.lines.iter().find(|line| &line.id == id))
    }

    pub fn update(&mut self, input: Input) -> Vec<Effect> {
        self.notice = None;
        if let Some((work, at)) = self.choosing.take() {
            return self.choose(work, at, input);
        }
        match input {
            Input::Up => self.step_vertical(-1),
            Input::Down => self.step_vertical(1),
            Input::Left => self.step_column(-1),
            Input::Right => self.step_column(1),
            Input::Tab(tab) => self.show_tab(tab),
            Input::Details => return self.selected_line().map(|line| Effect::Show(line.id.clone())).into_iter().collect(),
            Input::Scroll(by) => {
                if let Some(details) = &mut self.details {
                    details.scroll = details.scroll.saturating_add_signed(by);
                }
            }
            Input::Close => self.details = None,
            Input::Open => return self.open(),
            Input::Desk => match &self.desk {
                Some(desk) => self.attached = Some(desk.sandbox.clone()),
                None => self.notice = Some("the Desk is starting".into()),
            },
            Input::Release => match self.selected_line().filter(|line| line.workspace.is_some()) {
                Some(line) if line.agent.is_some() => self.notice = Some("pause it first with d".into()),
                Some(line) => return vec![Effect::Release(line.id.clone())],
                None => {}
            },
            Input::Pause => match self.selected_line().filter(|line| line.agent.is_some()) {
                Some(line) if report(line).is_some_and(|report| report.status == ProgramStatus::Working) => {
                    self.pausing = Some(line.id.clone());
                }
                Some(line) => return vec![Effect::Stop(line.id.clone())],
                None => {}
            },
            Input::Answer(yes) => {
                let pausing = self.pausing.take();
                return pausing.filter(|_| yes).map(Effect::Stop).into_iter().collect();
            }
            Input::Quit => return vec![Effect::Quit],
            Input::Click { work, at } => {
                let twice = self.last_click.as_ref().is_some_and(|(last, then)| last == &work && at - *then < DOUBLE_CLICK);
                self.select(Some(work.clone()));
                self.last_click = if twice { None } else { Some((work, at)) };
                if twice {
                    return self.open();
                }
            }
            Input::Type(bytes) => {
                return self.attached.clone().map(|sandbox| Effect::Type { sandbox, bytes }).into_iter().collect();
            }
            Input::Mouse(mouse) => {
                return self.attached.clone().map(|sandbox| Effect::Mouse { sandbox, mouse }).into_iter().collect();
            }
            Input::Detach => (self.attached, self.screen) = (None, None),
        }
        Vec::new()
    }

    /// Takes the server's latest Desk and Works, keeping the selection on one
    /// shown, and starts the Desk once each time it is found not running.
    pub fn show(&mut self, overview: Overview) -> Vec<Effect> {
        (self.lines, self.desk) = (overview.works, overview.desk);
        self.step_vertical(0);
        let start = self.desk.is_none() && !self.desk_asked;
        self.desk_asked = self.desk.is_none();
        if start { vec![Effect::LaunchDesk] } else { Vec::new() }
    }

    pub fn desk_focused(&self) -> bool {
        self.desk.as_ref().is_some_and(|desk| self.attached.as_ref() == Some(&desk.sandbox))
    }

    fn show_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.step_vertical(0);
    }

    /// Enters the selected Work: from the Inbox straight into its agent,
    /// elsewhere asking first which entry, the agent picked.
    fn open(&mut self) -> Vec<Effect> {
        let Some(work) = self.selected.clone() else { return Vec::new() };
        if self.tab == Tab::Inbox {
            return self.enter(&work, Entry::Agent);
        }
        self.choosing = Some((work, 0));
        Vec::new()
    }

    fn choose(&mut self, work: String, at: usize, input: Input) -> Vec<Effect> {
        let Some(entries) = self.lines.iter().find(|line| line.id == work).map(entries) else { return Vec::new() };
        let at = at.min(entries.len() - 1);
        match input {
            Input::Up => self.choosing = Some((work, at.saturating_sub(1))),
            Input::Down => self.choosing = Some((work, (at + 1).min(entries.len() - 1))),
            Input::Open => return self.enter(&work, entries[at].clone()),
            Input::Close => {}
            _ => self.choosing = Some((work, at)),
        }
        Vec::new()
    }

    /// Attaches to the entry, or starts it: the agent resuming its
    /// conversation if it has one, or delegating the Work.
    fn enter(&mut self, work: &str, entry: Entry) -> Vec<Effect> {
        let Some(line) = self.lines.iter().find(|line| line.id == work) else { return Vec::new() };
        match (entry, &line.agent) {
            (Entry::Agent, Some(agent)) => self.attached = Some(agent.sandbox.clone()),
            (Entry::Agent, None) => return vec![Effect::Launch(work.into())],
            (Entry::Shell(sandbox), _) => self.attached = Some(sandbox),
            (Entry::NewShell, _) => return vec![Effect::OpenShell(work.into())],
        }
        Vec::new()
    }

    fn step_vertical(&mut self, by: isize) {
        let list: Vec<&Line> = match self.tab {
            Tab::Inbox => self.inbox(),
            Tab::Agents => self.all(),
            Tab::Works => {
                let columns = self.columns();
                let first = columns.iter().position(|column| !column.is_empty());
                let at = self.column_of_selected(&columns).or(first).unwrap_or(0);
                columns.into_iter().nth(at).unwrap_or_default()
            }
        };
        self.select(step(&list, self.selected.as_deref(), by));
    }

    fn step_column(&mut self, by: isize) {
        if self.tab != Tab::Works {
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
            self.select(column.get(row.min(column.len() - 1)).map(|line| line.id.clone()));
        }
    }

    /// Selects the Work, sliding the open Works columns just enough to show it.
    fn select(&mut self, work: Option<String>) {
        self.selected = work;
        if let Some(at) = self.active_column() {
            self.first_open = self.first_open.clamp((at + 1).saturating_sub(OPEN), at);
        }
    }

    fn column_of_selected(&self, columns: &[Vec<&Line>]) -> Option<usize> {
        columns.iter().position(|column| column.iter().any(|line| Some(&line.id) == self.selected.as_ref()))
    }
}

/// What a Work's agent asks of a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attention {
    /// It waits, and no one has looked since.
    Look,
    /// It waits, and someone has looked and left it for later.
    Later,
    /// It works, or is starting.
    Leave,
}

/// None for a Work without an agent.
pub fn attention(line: &Line) -> Option<Attention> {
    attention_of(line.agent.as_ref())
}

/// What an agent asks of a person; none without one.
pub fn attention_of(agent: Option<&Agent>) -> Option<Attention> {
    Some(match agent?.status {
        None => Attention::Leave,
        Some(report) if report.status == ProgramStatus::Working => Attention::Leave,
        Some(report) if report.seen => Attention::Later,
        Some(_) => Attention::Look,
    })
}

pub fn report(line: &Line) -> Option<Report> {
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
pub(crate) mod tests {
    use super::*;
    use workit_protocol::{Agent, Workspace};

    pub(crate) fn line(id: &str, status: Status, agent: Option<(ProgramStatus, u64)>) -> Line {
        let workspace = agent.map(|_| Workspace { sandboxes: 1, cpu: None, memory: None, disk: None });
        let conversation = agent.is_some();
        let agent = agent.map(|status| Agent { sandbox: format!("x-{id}"), program: "claude".into(), running: 0, status: Some(Report { status: status.0, ago: status.1, seen: false }) });
        Line { id: id.into(), project: None, status, title: id.into(), blocked: false, blocked_by: Vec::new(), derives_from: Vec::new(), workspace, conversation, agent, shells: Vec::new() }
    }

    pub(crate) fn app() -> App {
        let lines = vec![
            line("work", Status::InProgress, Some((ProgramStatus::Working, 5))),
            line("short", Status::InReview, Some((ProgramStatus::Done, 30))),
            line("long", Status::InProgress, Some((ProgramStatus::Blocked, 600))),
            line("todo", Status::ToDo, None),
            line("later", Status::Backlog, None),
        ];
        App { lines, ..App::default() }
    }

    #[test]
    fn the_inbox_holds_only_agents_waiting_for_a_person_unseen_then_longest_first() {
        let mut app = app();
        let ids = |app: &App| app.inbox().iter().map(|line| line.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&app), ["long", "short"]);
        let long = app.lines.iter_mut().find(|line| line.id == "long").unwrap();
        long.agent.as_mut().unwrap().status.as_mut().unwrap().seen = true;
        assert_eq!(ids(&app), ["short", "long"]);
        assert_eq!(app.lines.iter().map(attention).collect::<Vec<_>>(), [
            Some(Attention::Leave),
            Some(Attention::Look),
            Some(Attention::Later),
            None,
            None
        ]);
    }

    #[test]
    fn the_open_works_columns_slide_only_when_the_selection_leaves_them() {
        let mut app = app();
        app.lines = COLUMNS.map(|status| line(&status.to_string(), status, None)).into();
        app.update(Input::Tab(Tab::Works));
        let mut open = Vec::new();
        for input in [Input::Right, Input::Right, Input::Right, Input::Right, Input::Left, Input::Left, Input::Left] {
            app.update(input);
            open.push(app.first_open);
        }
        assert_eq!(open, [0, 0, 1, 2, 2, 2, 1]);
    }

    #[test]
    fn the_works_view_moves_across_columns_past_empty_ones() {
        let mut app = app();
        app.tab = Tab::Works;
        app.lines.retain(|line| line.status != Status::InProgress);
        app.selected = Some("todo".into());
        app.update(Input::Right);
        assert_eq!(app.selected.as_deref(), Some("short"));
        app.lines.retain(|line| ![Status::Backlog, Status::ToDo].contains(&line.status));
        app.selected = None;
        app.update(Input::Tab(Tab::Works));
        assert_eq!(app.selected.as_deref(), Some("short"), "an empty first column does not leave nothing selected");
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
    fn entering_a_work_outside_the_inbox_lists_its_agent_its_shells_and_a_new_shell() {
        let mut app = app();
        app.tab = Tab::Works;
        app.selected = Some("todo".into());
        assert_eq!(app.update(Input::Open), []);
        assert_eq!(app.choosing, Some(("todo".into(), 0)), "the agent is picked first");
        for _ in 0..3 {
            app.update(Input::Down);
        }
        assert_eq!(app.update(Input::Open), [Effect::OpenShell("todo".into())], "past the last entry stays on a new shell");
        assert_eq!(app.choosing, None);

        app.lines.iter_mut().find(|line| line.id == "todo").unwrap().shells = vec!["x-1".into(), "x-2".into()];
        for input in [Input::Open, Input::Down, Input::Down, Input::Up, Input::Down, Input::Open] {
            app.update(input);
        }
        assert_eq!(app.attached.as_deref(), Some("x-2"), "an open shell is entered again");
        app.update(Input::Detach);
        for input in [Input::Open, Input::Close] {
            app.update(input);
        }
        assert_eq!((app.choosing.as_ref(), app.attached.as_ref()), (None, None));
    }

    #[test]
    fn details_ask_for_the_selected_ticket_and_scroll_no_higher_than_its_top() {
        let mut app = app();
        assert_eq!(app.update(Input::Details), []);
        app.selected = Some("todo".into());
        assert_eq!(app.update(Input::Details), [Effect::Show("todo".into())]);
        app.details = Some(Details { ticket: "ticket".into(), scroll: 0 });
        app.update(Input::Scroll(-3));
        app.update(Input::Scroll(2));
        assert_eq!(app.details.map(|details| details.scroll), Some(2));
        app.details = Some(Details { ticket: "ticket".into(), scroll: 0 });
        app.update(Input::Close);
        assert_eq!(app.details, None);
    }

    #[test]
    fn pausing_asks_first_only_while_the_agent_works() {
        let mut app = app();
        app.selected = Some("short".into());
        assert_eq!(app.update(Input::Pause), [Effect::Stop("short".into())]);
        app.selected = Some("todo".into());
        assert_eq!(app.update(Input::Pause), []);

        app.selected = Some("work".into());
        assert_eq!(app.update(Input::Pause), []);
        assert_eq!(app.update(Input::Answer(false)), []);
        assert_eq!(app.update(Input::Pause), []);
        assert_eq!(app.update(Input::Answer(true)), [Effect::Stop("work".into())]);
        assert_eq!(app.pausing, None);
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

    #[test]
    fn the_desk_starts_once_each_time_it_is_found_stopped() {
        let mut app = app();
        let desk = || Agent { sandbox: "x-desk".into(), program: "claude".into(), running: 0, status: None };
        let stopped = || Overview { desk: None, works: Vec::new() };
        let running = || Overview { desk: Some(desk()), works: Vec::new() };

        assert_eq!(app.show(stopped()), [Effect::LaunchDesk]);
        assert_eq!(app.show(stopped()), [], "not again while the first start is on its way");
        assert_eq!(app.show(running()), []);
        app.update(Input::Desk);
        assert!(app.desk_focused());
        app.update(Input::Detach);
        assert_eq!(app.show(stopped()), [Effect::LaunchDesk], "the Desk ended, so it starts again");
    }
}
