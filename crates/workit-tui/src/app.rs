//! What the TUI shows and what a person's keys and clicks ask of it. Nothing
//! here draws or talks to the server: `update` returns what to ask.

use std::collections::BTreeMap;
use std::mem;
use std::time::{Duration, Instant};

use workit_core::work::Status;
use workit_core::{SandboxId, WorkId, Workspace};
use workit_protocol::{Agent, Ask, Brief, Document, Edit, Event, Frame, Key, KeyModifiers, Limit, Line, Mouse, MouseAction, MouseButton, Need, Overview, ProgramStatus, Reply, Report};

use ratatui::crossterm::event::KeyCode;

use crate::cursor::Cursor;
use crate::item::{Act, AgentItem, InboxItem, WorkItem};
use crate::search::Search;
use crate::tree::graph;

/// Two clicks on one Work this close together open it.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// The statuses the Works view shows; the rest are agents' business, through the CLI.
pub const COLUMNS: [Status; 5] = [Status::Inbound, Status::Queued, Status::Processing, Status::Outbound, Status::Done];
/// How many Works columns open at once; the rest fold.
pub const OPEN: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Inbox,
    Works,
    Agents,
}

/// The pages a person sees before their first Work: what a Work is, how
/// Works are done, and where to start. Space turns them, and opens the Desk
/// from the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Work,
    Flow,
    Start,
}

impl Page {
    pub const ALL: [Page; 3] = [Page::Work, Page::Flow, Page::Start];

    fn next(self) -> Option<Page> {
        Page::ALL.into_iter().skip_while(|page| *page != self).nth(1)
    }

    fn back(self) -> Page {
        Page::ALL.into_iter().take_while(|page| *page != self).last().unwrap_or(self)
    }
}

#[derive(Debug, PartialEq)]
pub enum Input {
    Up,
    Down,
    Left,
    Right,
    Tab(Tab),
    /// Shows the selected Work's details.
    Details,
    /// Moves the details' cursor up or down its graph.
    Pick(isize),
    /// Centres the details on the picked Work.
    Go,
    /// Moves the brief up or down by lines.
    Scroll(i16),
    /// Moves the details' keys across them: from the graph to the brief,
    /// through its documents, and back.
    Turn(isize),
    /// Closes the details or the search, back to the list as it was.
    Close,
    /// Opens the search over every Work.
    Search,
    /// Text typed or pasted into the search.
    Write(String),
    /// Takes back the last character of the search.
    Erase,
    /// Moves the search's cursor up or down its results.
    Step(isize),
    /// Goes from the search to the Work in the Works view.
    Visit(WorkId),
    /// What a person does with the selected item, one it offers.
    Act(Act),
    /// Brings up the Desk over the TUI, or turns to the next page before the
    /// first Work.
    Desk,
    /// Turns back to the page before.
    Back,
    /// The answer to a question the app asked.
    Answer(bool),
    Quit,
    /// A press on a Work: on its own row it may be dragged, on its folded
    /// column it is only picked.
    Click { work: WorkId, at: Instant, on_row: bool },
    /// The pointer moved with the left button held, over a Works column or
    /// elsewhere.
    Hover(Option<Status>),
    /// The left button let go: a Work dragged over another column moves
    /// there.
    Drop(Option<Status>),
    /// A key for the sandbox a person interacts with.
    Key(Key),
    /// Text pasted into the sandbox a person interacts with.
    Paste(String),
    /// The mouse on the screen of the sandbox a person interacts with.
    Mouse(Mouse),
    /// Moves to another sandbox of the Work a person interacts in.
    Switch(SandboxId),
    /// Opens a person's shell in the Work a person interacts in.
    OpenShell,
    Leave,
}

/// What the app keeps hearing from the server while it is as it is.
#[derive(Debug, Clone, PartialEq)]
pub enum Subscription {
    /// The answer to this, asked again and again.
    Poll(Ask),
    /// The screen of the sandbox a person interacts with, at the size it is
    /// drawn, and what its program did since it was last shown.
    Screen(SandboxId),
}

/// What the TUI does after an input or an answer.
#[derive(Debug, PartialEq)]
pub enum Effect {
    /// Asks the server once; `receive` takes its answer.
    Ask(Ask),
    /// What a person does to the sandbox they interact with, sent in the
    /// order they did it.
    Send { sandbox: SandboxId, input: workit_protocol::Input },
    /// Puts the text on the clipboard of the terminal the TUI runs in.
    Copy(String),
    /// Pastes what the person's clipboard holds into the sandbox: an image
    /// as an image, anything else as the Ctrl-V it was asked with.
    PasteClipboard(SandboxId),
    Quit,
    /// Quits, since the server does not answer what the TUI cannot do without.
    Fail(String),
}

/// A Work pressed on its row and not yet let go, and the Works column under
/// the pointer.
#[derive(Debug, Clone, PartialEq)]
pub struct Drag {
    pub work: WorkId,
    pub over: Option<Status>,
}

/// A Work's details: the graph around the Work they are centred on, the row
/// picked on it, whose Work's facts and pages show, the briefs fetched so
/// far, and the column the keys go to.
#[derive(Debug, PartialEq)]
pub struct Details {
    /// The Work the graph is drawn around.
    pub root: WorkId,
    pub row: usize,
    pub briefs: BTreeMap<WorkId, Brief>,
    /// The graph first, then the brief, then each of its documents.
    pub column: usize,
    pub scroll: u16,
}

impl Details {
    pub fn on_graph(&self) -> bool {
        self.column == 0
    }

    /// The page shown beside the graph: the brief first, then its documents.
    pub fn page(&self) -> usize {
        self.column.saturating_sub(1)
    }

    /// The document shown; none while the brief is.
    pub fn document<'a>(&self, brief: &'a Brief) -> Option<&'a Document> {
        self.page().checked_sub(1).and_then(|at| brief.documents.get(at))
    }
}

/// Where a person is: at the tab's list, or at what they opened over it or
/// in its place. It alone is drawn on top and takes their keys.
#[derive(Debug, Default, PartialEq)]
pub enum Front {
    /// The tab's list, or a page while there is no Work.
    #[default]
    List,
    /// The search, in place of the list.
    Search(Search),
    /// The selected Work's details, over the list.
    Details(Details),
    /// Whether to pause this Work's working agent, asked over the list.
    Pausing(WorkId),
    /// A sandbox a person interacts with.
    Sandbox(Interaction),
}

/// A person inside a sandbox: a Work's agent or shell, or the Desk.
#[derive(Debug, PartialEq)]
pub struct Interaction {
    pub sandbox: SandboxId,
    /// The workspace whose sandboxes are beside it.
    pub workspace: Workspace,
    /// Its last frame.
    pub screen: Option<Frame>,
    /// The cells a person dragged over on a screen whose program left the
    /// mouse alone: where the drag began and where it is.
    pub selection: Option<((u16, u16), (u16, u16))>,
}

impl Interaction {
    fn send(&self, input: workit_protocol::Input) -> Effect {
        Effect::Send { sandbox: self.sandbox.clone(), input }
    }

    fn key(&mut self, key: Key) -> Effect {
        self.selection = None;
        if (key.code, key.modifiers) == PASTE { Effect::PasteClipboard(self.sandbox.clone()) } else { self.send(workit_protocol::Input::Key(key)) }
    }

    fn paste(&mut self, text: String) -> Effect {
        self.selection = None;
        self.send(workit_protocol::Input::Paste(text))
    }

    fn mouse(&mut self, mouse: Mouse) -> Option<Effect> {
        match &self.screen {
            Some(frame) if !frame.mouse => self.select_or_scroll(mouse),
            _ => Some(self.send(workit_protocol::Input::Mouse(mouse))),
        }
    }

    /// Where the program left the mouse alone, the wheel scrolls back
    /// through what left its screen, and the left button selects text as a
    /// terminal does: a press starts over, a drag stretches it, and letting
    /// go copies it. A click selects nothing.
    fn select_or_scroll(&mut self, mouse: Mouse) -> Option<Effect> {
        let at = (mouse.col, mouse.row);
        match (mouse.action, mouse.button) {
            (_, Some(MouseButton::WheelUp)) => return Some(self.send(workit_protocol::Input::Scroll(-WHEEL))),
            (_, Some(MouseButton::WheelDown)) => return Some(self.send(workit_protocol::Input::Scroll(WHEEL))),
            (MouseAction::Press, Some(MouseButton::Left)) => self.selection = Some((at, at)),
            (MouseAction::Motion, Some(MouseButton::Left)) => self.selection = self.selection.map(|(from, _)| (from, at)),
            (MouseAction::Release, _) => {
                let (from, _) = self.selection?;
                self.selection = (from != at).then_some((from, at));
                return self.selection.zip(self.screen.as_ref()).map(|((from, to), frame)| Effect::Copy(frame.text(from, to)));
            }
            _ => {}
        }
        None
    }
}

#[derive(Default)]
pub struct App {
    pub lines: Vec<Line>,
    /// The Desk's agent, while it runs.
    pub desk: Option<Agent>,
    /// The Claude account's usage limits; none while unknown.
    pub limits: Option<Vec<Limit>>,
    /// Asked the server to start the Desk, and has not seen it run since.
    desk_asked: bool,
    pub tab: Tab,
    /// On the list the tab shows.
    pub cursor: Cursor,
    pub front: Front,
    pub notice: Option<String>,
    /// The first of the open Works columns, moved only when the selection
    /// leaves them.
    pub first_open: usize,
    /// What each agent the Inbox waits on last said, by its sandbox, read
    /// without counting as seen.
    pub said: BTreeMap<SandboxId, Vec<String>>,
    last_click: Option<(WorkId, Instant)>,
    pub dragging: Option<Drag>,
    /// Works moved by dragging that the server does not show moved yet:
    /// where each was, and where it went.
    moves: BTreeMap<WorkId, (Status, Status)>,
    /// The page shown while the server shows no Work.
    pub page: Option<Page>,
    /// What workit needs and this machine lacks.
    pub problems: Vec<Need>,
}

/// How many lines of what an agent last said the Inbox shows.
const SAID: usize = 3;
/// How many lines a turn of the wheel scrolls.
const WHEEL: i16 = 3;
/// The key that pastes the person's clipboard, as Claude Code takes an image.
const PASTE: (workit_protocol::KeyCode, KeyModifiers) = (workit_protocol::KeyCode::Char('v'), KeyModifiers::CTRL);

/// What the TUI does for what a sandbox's program did.
fn effect(event: Event) -> Effect {
    match event {
        Event::Clipboard(text) => Effect::Copy(text),
    }
}
/// How far up from the bottom of an agent's screen its prompt box may start.
const PROMPT: usize = 12;

impl App {
    pub fn search(&self) -> Option<&Search> {
        if let Front::Search(search) = &self.front { Some(search) } else { None }
    }

    pub fn details(&self) -> Option<&Details> {
        if let Front::Details(details) = &self.front { Some(details) } else { None }
    }

    fn details_mut(&mut self) -> Option<&mut Details> {
        if let Front::Details(details) = &mut self.front { Some(details) } else { None }
    }

    /// The sandbox a person is inside.
    pub fn interaction(&self) -> Option<&Interaction> {
        if let Front::Sandbox(inside) = &self.front { Some(inside) } else { None }
    }

    fn interaction_mut(&mut self) -> Option<&mut Interaction> {
        if let Front::Sandbox(inside) = &mut self.front { Some(inside) } else { None }
    }

    /// Works waiting for a person, the latest to come first.
    pub fn inbox(&self) -> Vec<&Line> {
        let mut waiting: Vec<&Line> = self.lines.iter().filter(|line| line.inbox.is_some()).collect();
        waiting.sort_by_key(|line| line.inbox.as_ref().map(|waiting| waiting.ago));
        waiting
    }

    /// The Works that waited for this one and now wait for nothing.
    pub fn unblocked_by(&self, id: &WorkId) -> Vec<&Line> {
        self.lines.iter().filter(|line| !line.blocked && line.blocked_by.iter().any(|blocker| blocker == id)).collect()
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

    /// The sandboxes of the agents of the Works in the Inbox, while it shows.
    fn waited_on(&self) -> Vec<SandboxId> {
        let agents = self.inbox().into_iter().filter_map(|line| Some(line.agent.as_ref()?.sandbox.clone()));
        agents.filter(|_| self.tab == Tab::Inbox).collect()
    }

    /// What the server is to keep showing: the Works, those a search finds,
    /// what the agents the Inbox waits on say, and the screen a person
    /// interacts with.
    pub fn subscriptions(&self) -> Vec<Subscription> {
        let search = self.search().and_then(Search::asks).map(|query| Ask::Search { query: query.into() });
        let peeks = self.waited_on().into_iter().map(|sandbox| Ask::Peek { sandbox });
        let screen = self.interaction().map(|inside| Subscription::Screen(inside.sandbox.clone()));
        [Ask::Overview].into_iter().chain(search).chain(peeks).map(Subscription::Poll).chain(screen).collect()
    }

    /// Takes in what the server answered. A screen or a closing for a
    /// sandbox a person has since left is late, and dropped.
    pub fn receive(&mut self, ask: Ask, reply: Reply) -> Vec<Effect> {
        match (ask, reply) {
            (Ask::Overview, Reply::Overview(overview)) => return self.show(overview),
            (Ask::Search { query }, Reply::Found(works)) => {
                if let Front::Search(search) = &mut self.front {
                    search.receive(query, works, &self.lines);
                }
            }
            (Ask::Overview | Ask::Search { .. }, Reply::Refused(reason)) => return vec![Effect::Fail(reason)],
            (Ask::Peek { sandbox }, Reply::Screen(screen)) => self.peeked(sandbox, &screen),
            (Ask::Peek { .. }, Reply::Refused(_)) => {}
            (Ask::Screen { sandbox, .. }, Reply::View(view)) => {
                if let Some(inside) = self.interaction_mut().filter(|inside| inside.sandbox == sandbox) {
                    inside.screen = Some(view.frame);
                    return view.events.into_iter().map(effect).collect();
                }
            }
            (Ask::Screen { sandbox, .. }, Reply::Refused(_)) => self.closed(&sandbox),
            (Ask::Launch { workspace: Workspace::Desk, .. }, Reply::Opened { .. }) => {}
            (Ask::Launch { workspace: Workspace::Work(work), .. } | Ask::OpenShell { work }, Reply::Opened { sandbox }) => self.enter(sandbox, Workspace::Work(work)),
            (Ask::Brief { work }, Reply::Brief(brief)) => {
                if let Some(details) = self.details_mut() {
                    details.briefs.insert(work, brief);
                }
            }
            (Ask::Edit { work, .. }, Reply::Refused(reason)) => {
                if let Some((from, _)) = self.moves.remove(&work) {
                    self.set_status(&work, from);
                }
                self.notice = Some(reason);
            }
            (_, Reply::Refused(reason)) => self.notice = Some(reason),
            (_, Reply::Done) => {}
            (ask, reply) => return vec![Effect::Fail(format!("the server answered {ask:?} with {reply:?}"))],
        }
        Vec::new()
    }

    /// The sandbox closed: while a person is inside it, another of its
    /// Work's takes its place, or the list does.
    fn closed(&mut self, sandbox: &SandboxId) {
        let Some(inside) = self.interaction().filter(|inside| inside.sandbox == *sandbox) else { return };
        let workspace = inside.workspace.clone();
        match self.sandboxes_in().into_iter().find(|left| left != sandbox) {
            Some(next) => self.enter(next, workspace),
            None => self.front = Front::List,
        }
        self.notice = Some("the sandbox closed".into());
    }

    /// Keeps the last lines the agent wrote above its prompt box.
    fn peeked(&mut self, sandbox: SandboxId, screen: &Frame) {
        let lines = screen.lines();
        let tail = lines.len().saturating_sub(PROMPT);
        let prompt = lines.iter().skip(tail).position(|line| is_box(line)).map_or(lines.len(), |at| tail + at);
        let written: Vec<String> = lines[..prompt].iter().filter(|line| !line.trim().is_empty()).cloned().collect();
        let said = written[written.len().saturating_sub(SAID)..].to_vec();
        self.said.insert(sandbox, said);
    }

    /// Shows the Work in its new column at once, until the server shows it
    /// there too or refuses.
    fn move_to(&mut self, work: WorkId, to: Status) -> Effect {
        if let Some(line) = self.lines.iter_mut().find(|line| line.id == work) {
            self.moves.insert(work.clone(), (line.status, to));
            line.status = to;
        }
        Effect::Ask(Ask::Edit { work, edit: Box::new(Edit { status: Some(to), ..Edit::default() }) })
    }

    fn set_status(&mut self, work: &WorkId, status: Status) {
        if let Some(line) = self.lines.iter_mut().find(|line| line.id == *work) {
            line.status = status;
        }
    }

    fn hover(&mut self, over: Option<Status>) {
        if let Some(drag) = &mut self.dragging {
            drag.over = over;
        }
    }

    /// The Work being dragged and the other column it would move to, while
    /// it is over one.
    pub fn moving(&self) -> Option<(&WorkId, Status)> {
        let drag = self.dragging.as_ref()?;
        let line = self.lines.iter().find(|line| line.id == drag.work)?;
        drag.over.filter(|to| *to != line.status).map(|to| (&line.id, to))
    }

    pub fn selected_line(&self) -> Option<&Line> {
        self.cursor.selected.as_ref().and_then(|id| self.lines.iter().find(|line| &line.id == id))
    }

    pub fn update(&mut self, input: Input) -> Vec<Effect> {
        self.notice = None;
        match input {
            Input::Up => self.step_vertical(-1),
            Input::Down => self.step_vertical(1),
            Input::Left => self.step_column(-1),
            Input::Right => self.step_column(1),
            Input::Tab(tab) => self.show_tab(tab),
            Input::Details => return self.open_details(),
            Input::Pick(by) => return self.pick(by),
            Input::Go => return self.go(),
            Input::Scroll(by) => {
                if let Some(details) = self.details_mut() {
                    details.scroll = details.scroll.saturating_add_signed(by);
                }
            }
            Input::Turn(by) => self.turn(by),
            Input::Close | Input::Leave => self.front = Front::List,
            Input::Search => {
                self.front = Front::Search(Search::default());
                self.step_search(0);
            }
            Input::Write(text) => {
                if let Front::Search(search) = &mut self.front {
                    search.write(&text);
                }
            }
            Input::Erase => {
                if let Front::Search(search) = &mut self.front {
                    search.erase(&self.lines);
                }
            }
            Input::Step(by) => self.step_search(by),
            Input::Visit(work) => {
                (self.front, self.tab) = (Front::List, Tab::Works);
                self.select(Some(work));
            }
            Input::Act(act) => return self.act(act),
            Input::Desk => match self.page.and_then(Page::next) {
                Some(next) => self.page = Some(next),
                None => self.open_desk(),
            },
            Input::Back => self.page = self.page.map(Page::back),
            Input::Answer(yes) => {
                if let Front::Pausing(work) = mem::take(&mut self.front)
                    && yes
                {
                    return vec![Effect::Ask(Ask::Stop { workspace: Workspace::Work(work) })];
                }
            }
            Input::Quit => return vec![Effect::Quit],
            Input::Click { work, at, on_row } => {
                let twice = self.last_click.as_ref().is_some_and(|(last, then)| last == &work && at - *then < DOUBLE_CLICK);
                self.select(Some(work.clone()));
                self.dragging = on_row.then(|| Drag { work: work.clone(), over: None });
                self.last_click = if twice { None } else { Some((work, at)) };
                if let Some(act) = self.act_for(KeyCode::Enter).filter(|_| twice) {
                    return self.act(act);
                }
            }
            Input::Hover(over) => self.hover(over),
            Input::Drop(over) => {
                self.hover(over);
                let moved = self.moving().map(|(work, to)| (work.clone(), to));
                self.dragging = None;
                return moved.map(|(work, to)| self.move_to(work, to)).into_iter().collect();
            }
            Input::Key(key) => return self.interaction_mut().map(|inside| inside.key(key)).into_iter().collect(),
            Input::Paste(text) => return self.interaction_mut().map(|inside| inside.paste(text)).into_iter().collect(),
            Input::Mouse(mouse) => return self.interaction_mut().and_then(|inside| inside.mouse(mouse)).into_iter().collect(),
            Input::Switch(sandbox) => {
                if let Some(workspace) = self.interaction().map(|inside| inside.workspace.clone()) {
                    self.enter(sandbox, workspace);
                }
            }
            Input::OpenShell => {
                let work = self.interaction().and_then(|inside| inside.workspace.work().cloned());
                return work.map(|work| Effect::Ask(Ask::OpenShell { work })).into_iter().collect();
            }
        }
        Vec::new()
    }

    /// Opens the selected Work's details, its own row picked on its graph.
    fn open_details(&mut self) -> Vec<Effect> {
        let Some(root) = self.selected_line().map(|line| line.id.clone()) else { return Vec::new() };
        self.centre(root, BTreeMap::new())
    }

    /// Centres the details on the Work picked on their graph, keeping the
    /// briefs fetched so far.
    fn go(&mut self) -> Vec<Effect> {
        let Some(picked) = self.picked().map(|line| line.id.clone()) else { return Vec::new() };
        let Some(details) = self.details_mut().filter(|details| details.root != picked) else { return Vec::new() };
        let briefs = mem::take(&mut details.briefs);
        self.centre(picked, briefs)
    }

    /// Shows the details centred on `root`, its own row picked on its graph.
    fn centre(&mut self, root: WorkId, briefs: BTreeMap<WorkId, Brief>) -> Vec<Effect> {
        let row = self.graph_rows(&root).iter().position(|line| line.id == root).unwrap_or(0);
        self.front = Front::Details(Details { root: root.clone(), row, briefs, column: 0, scroll: 0 });
        vec![Effect::Ask(Ask::Brief { work: root })]
    }

    /// The Works down the graph around `root`, one a row, so a Work in
    /// both its history and its dependencies is there twice.
    fn graph_rows(&self, root: &WorkId) -> Vec<&Line> {
        graph(&self.lines, root).into_iter().flat_map(|(_, nodes)| nodes).map(|node| node.line).collect()
    }

    /// The Work on the details' picked row; the Work they opened on while
    /// its graph is empty.
    pub fn picked(&self) -> Option<&Line> {
        let details = self.details()?;
        self.graph_rows(&details.root).get(details.row).copied().or_else(|| self.lines.iter().find(|line| line.id == details.root))
    }

    /// The picked Work's brief, once fetched.
    pub fn picked_brief(&self) -> Option<&Brief> {
        self.details()?.briefs.get(&self.picked()?.id)
    }

    /// Moves the details' cursor along its graph, and fetches the brief of
    /// the Work it lands on.
    fn pick(&mut self, by: isize) -> Vec<Effect> {
        let Some(details) = self.details() else { return Vec::new() };
        let last = self.graph_rows(&details.root).len().saturating_sub(1);
        let row = details.row.saturating_add_signed(by).min(last);
        if let Some(details) = self.details_mut().filter(|details| details.row != row) {
            (details.row, details.scroll) = (row, 0);
            return self.picked().map(|line| Effect::Ask(Ask::Brief { work: line.id.clone() })).into_iter().collect();
        }
        Vec::new()
    }

    /// Moves the details' keys across the graph and the picked Work's pages,
    /// stopping at either end; a page turned to shows its top.
    fn turn(&mut self, by: isize) {
        let documents = self.picked_brief().map_or(0, |brief| brief.documents.len());
        if let Some(details) = self.details_mut() {
            details.column = details.column.saturating_add_signed(by).min(documents + 1);
            details.scroll = 0;
        }
    }

    fn open_desk(&mut self) {
        if let Some(problem) = self.problems.iter().find(|problem| problem.blocks) {
            self.notice = Some(format!("no agent runs without {}; {}", problem.what, problem.fix));
            return;
        }
        match &self.desk {
            Some(desk) => self.enter(desk.sandbox.clone(), Workspace::Desk),
            None => self.notice = Some("the Desk is starting".into()),
        }
    }

    /// Takes the server's latest Desk and Works, keeping the selection on one
    /// shown, and starts the Desk once each time it is found not running.
    /// The pages before the first Work stay where they were turned to, and
    /// go with it; the details' cursor stays on its graph.
    fn show(&mut self, overview: Overview) -> Vec<Effect> {
        (self.lines, self.desk, self.limits) = (overview.works, overview.desk, overview.limits);
        self.page = if self.lines.is_empty() { Some(self.page.unwrap_or(Page::Work)) } else { None };
        let shown = |lines: &[Line], work: &WorkId, to: Status| lines.iter().any(|line| line.id == *work && line.status == to);
        self.moves.retain(|work, (_, to)| !shown(&self.lines, work, *to));
        for (work, (_, to)) in self.moves.clone() {
            self.set_status(&work, to);
        }
        let waited = self.waited_on();
        self.said.retain(|sandbox, _| waited.contains(sandbox));
        self.step_vertical(0);
        self.step_search(0);
        let last = self.details().map(|details| self.graph_rows(&details.root).len().saturating_sub(1));
        if let Some((details, last)) = self.details_mut().zip(last) {
            details.row = details.row.min(last);
        }
        let start = self.desk.is_none() && !self.desk_asked;
        self.desk_asked = self.desk.is_none();
        if start { vec![Effect::Ask(Ask::Launch { workspace: Workspace::Desk, account: None })] } else { Vec::new() }
    }

    /// Interacts with the sandbox, a Work's or the Desk's.
    pub fn enter(&mut self, sandbox: SandboxId, workspace: Workspace) {
        self.front = Front::Sandbox(Interaction { sandbox, workspace, screen: None, selection: None });
    }

    /// The sandboxes open in the Work a person interacts in: its agent's,
    /// then their shells.
    pub fn sandboxes_in(&self) -> Vec<SandboxId> {
        let Some(line) = self.interacting_in() else { return Vec::new() };
        line.agent.iter().map(|agent| agent.sandbox.clone()).chain(line.shells.iter().cloned()).collect()
    }

    /// The Work a person interacts in; none in the Desk.
    pub fn interacting_in(&self) -> Option<&Line> {
        let work = self.interaction()?.workspace.work()?;
        self.lines.iter().find(|line| &line.id == work)
    }

    pub fn desk_focused(&self) -> bool {
        self.interaction().is_some_and(|inside| inside.workspace == Workspace::Desk)
    }

    fn show_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.select(self.cursor.selected.clone());
    }

    /// What a person may do with the selected Work, as the tab shows it.
    pub fn acts(&self) -> Vec<Act> {
        let Some(line) = self.selected_line() else { return Vec::new() };
        match self.tab {
            Tab::Inbox => InboxItem::of(line).map_or(Vec::new(), |item| item.acts()),
            Tab::Works => WorkItem::from(line).acts(),
            Tab::Agents => AgentItem::from(line).acts(),
        }
    }

    /// The act the key does on the selected Work, if it offers one.
    pub fn act_for(&self, key: KeyCode) -> Option<Act> {
        self.acts().into_iter().find(|act| act.key() == key)
    }

    fn act(&mut self, act: Act) -> Vec<Effect> {
        let Some(line) = self.selected_line() else { return Vec::new() };
        let id = line.id.clone();
        match act {
            Act::Dismiss => return vec![Effect::Ask(Ask::Dismiss { work: id })],
            Act::Interact => {
                if let Some(agent) = line.agent.as_ref().map(|agent| agent.sandbox.clone()) {
                    self.enter(agent, Workspace::Work(id));
                }
            }
            Act::Resume | Act::Delegate => return vec![Effect::Ask(Ask::Launch { workspace: Workspace::Work(id), account: None })],
            Act::Pause { working: true } => self.front = Front::Pausing(id),
            Act::Pause { working: false } => return vec![Effect::Ask(Ask::Stop { workspace: Workspace::Work(id) })],
            Act::Release => return vec![Effect::Ask(Ask::Release { work: id })],
        }
        Vec::new()
    }

    /// Moves the cursor, sliding the open Works columns just enough to show it.
    fn step_vertical(&mut self, by: isize) {
        self.cursor = self.cursor.step(&self.list(), by);
        if let Some(at) = self.active_column() {
            self.first_open = self.first_open.clamp((at + 1).saturating_sub(OPEN), at);
        }
    }

    fn step_search(&mut self, by: isize) {
        if let Front::Search(search) = &mut self.front {
            search.step(&self.lines, by);
        }
    }

    /// The Works up and down move through on the tab shown.
    fn list(&self) -> Vec<&Line> {
        match self.tab {
            Tab::Inbox => self.inbox(),
            Tab::Agents => self.all(),
            Tab::Works => {
                let columns = self.columns();
                let first = columns.iter().position(|column| !column.is_empty());
                let at = self.column_of_selected(&columns).or(first).unwrap_or(0);
                columns.into_iter().nth(at).unwrap_or_default()
            }
        }
    }

    fn step_column(&mut self, by: isize) {
        if self.tab != Tab::Works {
            return;
        }
        let columns = self.columns();
        let from = self.column_of_selected(&columns);
        let row = from.and_then(|at| columns[at].iter().position(|line| Some(&line.id) == self.cursor.selected.as_ref())).unwrap_or(0);
        let mut at = from.map_or(0, |at| at as isize + by);
        while (0..columns.len() as isize).contains(&at) && columns[at as usize].is_empty() {
            at += by;
        }
        if let Some(column) = usize::try_from(at).ok().and_then(|at| columns.get(at)) {
            self.select(column.get(row.min(column.len() - 1)).map(|line| line.id.clone()));
        }
    }

    fn select(&mut self, work: Option<WorkId>) {
        self.cursor = Cursor::on(work);
        self.step_vertical(0);
    }

    fn column_of_selected(&self, columns: &[Vec<&Line>]) -> Option<usize> {
        columns.iter().position(|column| column.iter().any(|line| Some(&line.id) == self.cursor.selected.as_ref()))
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

/// A box's top edge or a rule, as a prompt box is drawn.
fn is_box(line: &str) -> bool {
    let line = line.trim();
    line.starts_with('╭') || (line.chars().count() > 10 && line.chars().all(|char| char == '─'))
}

/// What an agent asks of a person; none without one.
pub fn attention(agent: Option<&Agent>) -> Option<Attention> {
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use workit_protocol::{Agent, Notice, View, Usage};

    /// The sandbox a person is inside, and its Work.
    fn inside(app: &App) -> Option<(&str, Option<&str>)> {
        app.interaction().map(|inside| (inside.sandbox.as_str(), inside.workspace.work().map(WorkId::as_str)))
    }

    fn screen_of(sandbox: &str) -> Ask {
        Ask::Screen { sandbox: sandbox.into(), cols: 1, rows: 1, since: None }
    }

    fn moved(work: &str, to: Status) -> Ask {
        Ask::Edit { work: work.into(), edit: Box::new(Edit { status: Some(to), ..Edit::default() }) }
    }

    pub(crate) fn line(id: &str, status: Status, agent: Option<(ProgramStatus, u64)>) -> Line {
        let workspace = agent.map(|_| Usage { sandboxes: 1, cpu: None, memory: None, disk: None });
        let conversation = agent.is_some();
        let waits = agent.filter(|(status, _)| *status != ProgramStatus::Working);
        let inbox = waits.map(|(_, ago)| Notice { ago, finished: false, updates: Vec::new() });
        let agent = agent.map(|status| Agent { sandbox: format!("x-{id}").as_str().into(), account: "claude".parse().unwrap(), running: 0, status: Some(Report { status: status.0, ago: status.1, seen: false }) });
        Line { id: id.into(), project: "p".into(), status, title: id.into(), blocked: false, blocked_by: Vec::new(), derives_from: Vec::new(), workspace, conversation, agent, shells: Vec::new(), inbox, threads: Vec::new() }

    }

    pub(crate) fn app() -> App {
        let lines = vec![
            line("work", Status::Processing, Some((ProgramStatus::Working, 5))),
            line("short", Status::Outbound, Some((ProgramStatus::Done, 30))),
            line("long", Status::Processing, Some((ProgramStatus::Blocked, 600))),
            line("todo", Status::Queued, None),
            line("later", Status::Inbound, None),
        ];
        App { lines, ..App::default() }
    }

    #[test]
    fn the_inbox_holds_only_works_with_news_the_latest_first_and_agents_say_what_they_ask() {
        let mut app = app();
        let ids = |app: &App| app.inbox().iter().map(|line| line.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&app), ["short", "long"]);
        let long = app.lines.iter_mut().find(|line| line.id == "long").unwrap();
        long.agent.as_mut().and_then(|agent| agent.status.as_mut()).unwrap().seen = true;
        assert_eq!(app.lines.iter().map(|line| attention(line.agent.as_ref())).collect::<Vec<_>>(), [
            Some(Attention::Leave),
            Some(Attention::Look),
            Some(Attention::Later),
            None,
            None
        ]);
    }

    #[test]
    fn a_preview_holds_the_last_lines_an_agent_wrote_above_its_prompt() {
        let text = ["● Fixed the test.", "", "The store test races.", "Shall I fix it?", "", "╭──────────────────╮", "│ >                │", "╰──────────────────╯", "  ? for shortcuts"];
        let cells = text.iter().flat_map(|row| {
            let mut row: Vec<workit_protocol::Cell> = row.chars().map(|char| workit_protocol::Cell { text: char.to_string(), ..Default::default() }).collect();
            row.resize(30, workit_protocol::Cell::default());
            row
        });
        let screen = Frame { cols: 30, rows: text.len() as u16, cells: cells.collect(), cursor: None, mouse: false, links: Vec::new(), scrolled: 0 };
        let mut app = app();
        app.receive(Ask::Peek { sandbox: "x".into() }, Reply::Screen(screen));
        let said = ["● Fixed the test.", "The store test races.", "Shall I fix it?"].map(String::from).to_vec();
        assert_eq!(app.said.get(&"x".into()), Some(&said));
    }

    #[test]
    fn esc_dismisses_whatever_news_waits_in_the_inbox() {
        let mut app = app();
        let todo = app.lines.iter_mut().find(|line| line.id == "todo").unwrap();
        todo.status = Status::Done;
        todo.inbox = Some(Notice { ago: 0, finished: true, updates: Vec::new() });
        let later = app.lines.iter_mut().find(|line| line.id == "later").unwrap();
        later.blocked_by = vec!["todo".into()];
        assert_eq!(app.unblocked_by(&"todo".into()).iter().map(|line| line.id.as_str()).collect::<Vec<_>>(), ["later"]);

        app.cursor.selected = Some("todo".into());
        assert_eq!(press(&mut app, KeyCode::Esc), [Effect::Ask(Ask::Dismiss { work: "todo".into() })]);
        assert_eq!(press(&mut app, KeyCode::Enter), [], "Enter goes into a Work, and a finished one has nowhere to go");

        app.cursor.selected = Some("long".into());
        assert_eq!(press(&mut app, KeyCode::Esc), [Effect::Ask(Ask::Dismiss { work: "long".into() })], "what an agent said is dismissed too");
    }

    /// What the key does on the selected Work, routed as a terminal's would be.
    fn press(app: &mut App, key: KeyCode) -> Vec<Effect> {
        app.act_for(key).map(|act| app.update(Input::Act(act))).unwrap_or_default()
    }

    #[test]
    fn a_work_leaving_the_inbox_leaves_the_cursor_where_it_was() {
        let mut app = app();
        app.lines = [("a", 1), ("b", 2), ("c", 3), ("d", 4)].map(|(id, ago)| line(id, Status::Processing, Some((ProgramStatus::Done, ago)))).into();
        let leave = |app: &mut App, work: &str| {
            let works = app.lines.iter().cloned().map(|line| if line.id == work { Line { inbox: None, ..line } } else { line }).collect();
            app.receive(Ask::Overview, Reply::Overview(Overview { desk: None, works, limits: None }));
            app.cursor.selected.clone()
        };
        app.update(Input::Down);
        app.update(Input::Down);
        assert_eq!(leave(&mut app, "b").as_ref().map(WorkId::as_str), Some("c"), "the one below takes its row");
        app.update(Input::Down);
        assert_eq!(leave(&mut app, "d").as_ref().map(WorkId::as_str), Some("c"), "the last gives way to the one above");

        let news = app.lines.iter_mut().find(|line| line.id == "a").unwrap();
        news.inbox.as_mut().unwrap().ago = 9;
        app.receive(Ask::Overview, Reply::Overview(Overview { desk: None, works: app.lines.clone(), limits: None }));
        assert_eq!(app.cursor.selected.as_ref().map(WorkId::as_str), Some("c"), "a Work still there keeps the cursor as the list reorders");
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
        app.lines.retain(|line| line.status != Status::Processing);
        app.cursor.selected = Some("todo".into());
        app.update(Input::Right);
        assert_eq!(app.cursor.selected.as_ref().map(WorkId::as_str), Some("short"));
        app.lines.retain(|line| ![Status::Inbound, Status::Queued].contains(&line.status));
        app.cursor.selected = None;
        app.update(Input::Tab(Tab::Works));
        assert_eq!(app.cursor.selected.as_ref().map(WorkId::as_str), Some("short"), "an empty first column does not leave nothing selected");
    }

    #[test]
    fn enter_on_the_board_interacts_with_an_agent_and_delegates_a_work_without_one() {
        let mut app = app();
        app.update(Input::Tab(Tab::Works));
        app.cursor.selected = Some("todo".into());
        assert_eq!(press(&mut app, KeyCode::Enter), [Effect::Ask(Ask::Launch { workspace: Workspace::Work("todo".into()), account: None })]);
        app.cursor.selected = Some("long".into());
        assert_eq!(press(&mut app, KeyCode::Enter), []);
        assert_eq!(inside(&app), Some(("x-long", Some("long"))));
    }

    #[test]
    fn a_finished_work_without_an_agent_offers_nothing() {
        let mut app = app();
        app.update(Input::Tab(Tab::Works));
        app.lines.push(line("old", Status::Done, None));
        app.cursor.selected = Some("old".into());
        assert_eq!(app.acts(), []);
        assert_eq!(press(&mut app, KeyCode::Enter), []);
    }

    /// A brief whose documents are named so, each holding its name.
    pub(crate) fn brief(documents: &[&str]) -> Brief {
        let documents = documents.iter().map(|name| Document { name: (*name).into(), text: (*name).into() }).collect();
        Brief { revision: 1, created: "2026-12-16".into(), body: "body".into(), documents }
    }

    /// Opens the Work's details, and answers with its brief.
    pub(crate) fn showing(app: &mut App, work: &str, brief: Brief) {
        app.cursor.selected = Some(work.into());
        app.update(Input::Details);
        app.receive(Ask::Brief { work: work.into() }, Reply::Brief(brief));
    }

    /// `todo` came from `work` and led to `later`, and `long` waits for it.
    pub(crate) fn related() -> App {
        let mut app = app();
        let mut relate = |id: &str, derives_from: &[&str], blocked_by: &[&str]| {
            let line = app.lines.iter_mut().find(|line| line.id == id).unwrap();
            line.derives_from = derives_from.iter().map(|id| (*id).into()).collect();
            line.blocked_by = blocked_by.iter().map(|id| (*id).into()).collect();
        };
        relate("todo", &["work"], &[]);
        relate("later", &["todo"], &[]);
        relate("long", &[], &["todo"]);
        app
    }

    #[test]
    fn details_open_on_the_selected_work_and_keep_only_briefs_fetched_while_open() {
        let mut app = app();
        assert_eq!(app.update(Input::Details), []);
        app.cursor.selected = Some("todo".into());
        assert_eq!(app.update(Input::Details), [Effect::Ask(Ask::Brief { work: "todo".into() })]);
        assert_eq!(app.picked().map(|line| line.id.as_str()), Some("todo"), "a Work alone is picked on its empty graph");
        app.receive(Ask::Brief { work: "todo".into() }, Reply::Brief(brief(&[])));
        assert!(app.picked_brief().is_some());

        app.update(Input::Close);
        app.receive(Ask::Brief { work: "todo".into() }, Reply::Brief(brief(&[])));
        assert_eq!(app.front, Front::List);
    }

    #[test]
    fn the_details_cursor_walks_the_graph_fetching_each_brief_and_staying_on_it() {
        let mut app = related();
        showing(&mut app, "todo", brief(&[]));
        let picked = |app: &App| app.picked().map(|line| line.id.clone());

        app.details_mut().unwrap().scroll = 5;
        assert_eq!(app.update(Input::Pick(-1)), [Effect::Ask(Ask::Brief { work: "work".into() })]);
        assert_eq!(app.details().map(|details| details.scroll), Some(0), "a new Work's brief starts at its top");
        assert_eq!(app.update(Input::Pick(-1)), [], "the cursor stops at the top");
        assert_eq!(app.update(Input::Pick(10)), [Effect::Ask(Ask::Brief { work: "long".into() })], "past History into Dependencies, stopping at the bottom");

        let mut overview = Overview { desk: None, works: app.lines.clone(), limits: None };
        overview.works.iter_mut().for_each(|line| line.blocked_by.clear());
        app.receive(Ask::Overview, Reply::Overview(overview));
        assert_eq!(picked(&app).as_ref().map(WorkId::as_str), Some("later"), "the graph shrank under the cursor");
    }

    #[test]
    fn going_to_a_picked_work_centres_the_details_on_it_and_keeps_the_briefs_fetched() {
        let mut app = related();
        showing(&mut app, "todo", brief(&[]));
        assert_eq!(app.update(Input::Go), [], "the Work they are centred on already");

        app.update(Input::Pick(-1));
        app.receive(Ask::Brief { work: "work".into() }, Reply::Brief(brief(&[])));
        assert_eq!(app.update(Input::Go), [Effect::Ask(Ask::Brief { work: "work".into() })]);
        let details = app.details().unwrap();
        assert_eq!((details.root.as_str(), details.column, details.scroll), ("work", 0, 0));
        assert_eq!(app.picked().map(|line| line.id.as_str()), Some("work"), "its own row picked");
        assert_eq!(details.briefs.keys().map(WorkId::as_str).collect::<Vec<_>>(), ["todo", "work"]);
        assert_eq!(app.cursor.selected.as_ref().map(WorkId::as_str), Some("todo"), "the list keeps its selection");
    }

    #[test]
    fn details_turn_from_the_graph_through_the_brief_and_its_documents_and_stop_at_either_end() {
        let mut app = app();
        showing(&mut app, "todo", brief(&["report.md", "repro.sh"]));
        let shown = |app: &App| {
            let details = app.details().unwrap();
            (details.on_graph(), details.document(app.picked_brief().unwrap()).map(|document| document.name.clone()))
        };
        app.update(Input::Turn(-1));
        assert_eq!(shown(&app), (true, None), "the graph comes first");
        app.update(Input::Turn(1));
        assert_eq!(shown(&app), (false, None), "then the brief");
        app.update(Input::Scroll(5));
        app.update(Input::Turn(1));
        assert_eq!(shown(&app), (false, Some("report.md".into())));
        assert_eq!(app.details().unwrap().scroll, 0, "a page turned shows its top");
        app.update(Input::Turn(1));
        app.update(Input::Turn(1));
        assert_eq!(shown(&app), (false, Some("repro.sh".into())));
    }

    #[test]
    fn the_brief_scrolls_no_higher_than_its_top() {
        let mut app = app();
        showing(&mut app, "todo", brief(&[]));
        app.update(Input::Turn(1));
        app.update(Input::Scroll(-3));
        app.update(Input::Scroll(2));
        assert_eq!(app.details().map(|details| details.scroll), Some(2));
    }

    #[test]
    fn pausing_asks_first_only_while_the_agent_works() {
        let mut app = app();
        app.update(Input::Tab(Tab::Works));
        app.cursor.selected = Some("short".into());
        assert_eq!(press(&mut app, KeyCode::Char('d')), [Effect::Ask(Ask::Stop { workspace: Workspace::Work("short".into()) })]);
        app.cursor.selected = Some("todo".into());
        assert_eq!(press(&mut app, KeyCode::Char('d')), []);

        app.cursor.selected = Some("work".into());
        assert_eq!(press(&mut app, KeyCode::Char('d')), []);
        assert_eq!(app.update(Input::Answer(false)), []);
        assert_eq!(press(&mut app, KeyCode::Char('d')), []);
        assert_eq!(app.update(Input::Answer(true)), [Effect::Ask(Ask::Stop { workspace: Workspace::Work("work".into()) })]);
        assert_eq!(app.front, Front::List);
    }

    #[test]
    fn interacting_with_a_work_keeps_its_shells_beside_and_falls_back_to_one_left_when_a_sandbox_closes() {
        let mut app = app();
        app.update(Input::Tab(Tab::Agents));
        app.cursor.selected = Some("long".into());
        app.lines.iter_mut().find(|line| line.id == "long").unwrap().shells = vec!["s1".into()];
        press(&mut app, KeyCode::Enter);
        assert_eq!(inside(&app), Some(("x-long", Some("long"))), "the agent first");
        assert_eq!(app.sandboxes_in(), ["x-long", "s1"]);

        assert_eq!(app.update(Input::OpenShell), [Effect::Ask(Ask::OpenShell { work: "long".into() })]);
        app.update(Input::Switch("s1".into()));
        assert_eq!(inside(&app).map(|(sandbox, _)| sandbox), Some("s1"));
        app.receive(screen_of("x-long"), Reply::Refused("it is not open".into()));
        assert_eq!(inside(&app).map(|(sandbox, _)| sandbox), Some("s1"), "a sandbox left before it closed is no news");
        app.receive(screen_of("s1"), Reply::Refused("it is not open".into()));
        assert_eq!(inside(&app).map(|(sandbox, _)| sandbox), Some("x-long"), "an exited shell hands back to the agent");
        app.lines.iter_mut().find(|line| line.id == "long").unwrap().shells.clear();
        app.receive(screen_of("x-long"), Reply::Refused("it is not open".into()));
        assert_eq!(inside(&app), None, "nothing left, back to the list");

        app.update(Input::Desk);
        assert_eq!(inside(&app).and_then(|(_, work)| work), None, "the Desk has no workspace for shells");
    }

    #[test]
    fn a_drag_selects_and_copies_text_unless_the_program_reads_the_mouse() {
        let mut app = app();
        app.enter("x-long".into(), Workspace::Work("long".into()));
        let cells = "hello world".chars().map(|text| workit_protocol::Cell { text: text.into(), ..Default::default() }).collect();
        app.interaction_mut().unwrap().screen = Some(Frame { cols: 11, rows: 1, cells, cursor: None, mouse: false, links: Vec::new(), scrolled: 0 });
        let left = |action, col| Input::Mouse(Mouse { action, button: Some(MouseButton::Left), col, row: 0 });
        let release = |col| Input::Mouse(Mouse { action: MouseAction::Release, button: None, col, row: 0 });

        assert_eq!(app.update(left(MouseAction::Press, 6)), []);
        assert_eq!(app.update(left(MouseAction::Motion, 10)), []);
        assert_eq!(app.update(release(10)), [Effect::Copy("world".into())]);
        assert_eq!(app.interaction().unwrap().selection, Some(((6, 0), (10, 0))), "it stays lit");
        app.update(Input::Key(Key::new(workit_protocol::KeyCode::Char('x'))));
        assert_eq!(app.interaction().unwrap().selection, None, "typing clears it");

        app.update(left(MouseAction::Press, 3));
        assert_eq!(app.update(release(3)), [], "a click copies nothing");

        app.interaction_mut().unwrap().screen.as_mut().unwrap().mouse = true;
        assert!(matches!(app.update(left(MouseAction::Press, 3))[..], [Effect::Send { input: workit_protocol::Input::Mouse(_), .. }]), "the program's own");
    }

    #[test]
    fn in_a_sandbox_what_a_person_does_goes_to_it_and_what_its_program_did_comes_back() {
        use workit_protocol::{Input as Sent, KeyCode as Code};
        let mut app = app();
        app.enter("x-long".into(), Workspace::Work("long".into()));
        app.interaction_mut().unwrap().screen = Some(Frame { cols: 1, rows: 1, cells: vec![workit_protocol::Cell::default()], cursor: None, mouse: false, links: Vec::new(), scrolled: 0 });
        let sent = |input| vec![Effect::Send { sandbox: "x-long".into(), input }];
        let wheel = |button| Input::Mouse(Mouse { action: MouseAction::Press, button: Some(button), col: 0, row: 0 });

        let shift_enter = Key::new(Code::Enter).modifiers(KeyModifiers::SHIFT);
        assert_eq!(app.update(Input::Key(shift_enter)), sent(Sent::Key(shift_enter)));
        assert_eq!(app.update(Input::Paste("a\nb".into())), sent(Sent::Paste("a\nb".into())));
        let ctrl_v = Key::new(Code::Char('v')).modifiers(KeyModifiers::CTRL);
        assert_eq!(app.update(Input::Key(ctrl_v)), [Effect::PasteClipboard("x-long".into())], "the clipboard, which may hold an image");
        assert_eq!(app.update(wheel(MouseButton::WheelUp)), sent(Sent::Scroll(-WHEEL)), "back through what left the screen");
        assert_eq!(app.update(wheel(MouseButton::WheelDown)), sent(Sent::Scroll(WHEEL)));
        app.interaction_mut().unwrap().screen.as_mut().unwrap().mouse = true;
        assert!(matches!(app.update(wheel(MouseButton::WheelUp))[..], [Effect::Send { input: Sent::Mouse(_), .. }]), "the program's own");

        let frame = app.interaction().unwrap().screen.clone().unwrap();
        let events = vec![Event::Clipboard("copied".into())];
        assert_eq!(app.receive(screen_of("x-long"), Reply::View(View { frame, events, next: 0 })), [Effect::Copy("copied".into())]);
    }

    #[test]
    fn a_second_click_on_the_same_work_soon_after_opens_it() {
        let mut app = app();
        app.update(Input::Tab(Tab::Works));
        let at = Instant::now();
        assert_eq!(app.update(Input::Click { work: "todo".into(), at, on_row: true }), []);
        assert_eq!(app.update(Input::Click { work: "todo".into(), at: at + Duration::from_millis(200), on_row: true }), [Effect::Ask(Ask::Launch { workspace: Workspace::Work("todo".into()), account: None })]);
        app.update(Input::Click { work: "todo".into(), at: at + Duration::from_secs(5), on_row: true });
        assert_eq!(app.update(Input::Click { work: "short".into(), at: at + Duration::from_millis(5100), on_row: true }), []);
    }

    #[test]
    fn the_desk_starts_once_each_time_it_is_found_stopped() {
        let mut app = app();
        let agent = || Agent { sandbox: "x-desk".into(), account: "claude".parse().unwrap(), running: 0, status: None };
        let works = app.lines.clone();
        let stopped = || Overview { desk: None, works: works.clone(), limits: None };
        let running = || Overview { desk: Some(agent()), works: works.clone(), limits: None };

        assert_eq!(app.receive(Ask::Overview, Reply::Overview(stopped())), [Effect::Ask(Ask::Launch { workspace: Workspace::Desk, account: None })]);
        assert_eq!(app.receive(Ask::Overview, Reply::Overview(stopped())), [], "not again while the first start is on its way");
        assert_eq!(app.receive(Ask::Overview, Reply::Overview(running())), []);
        app.update(Input::Desk);
        assert!(app.desk_focused());
        app.update(Input::Leave);
        assert_eq!(app.receive(Ask::Overview, Reply::Overview(stopped())), [Effect::Ask(Ask::Launch { workspace: Workspace::Desk, account: None })], "the Desk ended, so it starts again");
    }

    #[test]
    fn before_the_first_work_space_turns_the_pages_then_opens_the_desk() {
        let mut app = App::default();
        let desk = Agent { sandbox: "x-desk".into(), account: "claude".parse().unwrap(), running: 0, status: None };
        app.receive(Ask::Overview, Reply::Overview(Overview { desk: Some(desk), works: Vec::new(), limits: None }));
        assert_eq!(app.page, Some(Page::Work));

        app.update(Input::Back);
        assert_eq!(app.page, Some(Page::Work), "there is nothing before the first");
        app.update(Input::Desk);
        assert_eq!(app.page, Some(Page::Flow));
        app.update(Input::Back);
        assert_eq!(app.page, Some(Page::Work), "Backspace turns back");
        for _ in Page::ALL {
            app.update(Input::Desk);
        }
        assert!(app.desk_focused(), "the last page opens the Desk");

        app.update(Input::Leave);
        assert_eq!(app.page, Some(Page::Start), "coming back finds the page it left");
        app.receive(Ask::Overview, Reply::Overview(Overview { desk: None, works: vec![line("first", Status::Inbound, None)], limits: None }));
        assert_eq!(app.page, None, "the first Work ends the pages");
    }

    #[test]
    fn the_desk_stays_shut_while_a_problem_keeps_agents_from_running() {
        let mut app = app();
        app.desk = Some(Agent { sandbox: "x-desk".into(), account: "claude".parse().unwrap(), running: 0, status: None });
        app.problems = vec![Need { what: "bwrap".into(), fix: "install it".into(), blocks: true, met: false }];
        app.update(Input::Desk);
        assert!(!app.desk_focused());
        assert_eq!(app.notice.as_deref(), Some("no agent runs without bwrap; install it"));

        app.problems = vec![Need { what: "a token".into(), fix: "log in".into(), blocks: false, met: false }];
        app.update(Input::Desk);
        assert!(app.desk_focused(), "one that does not block lets it open");
    }

    fn found(app: &mut App, query: &str, works: &[&str]) {
        app.receive(Ask::Search { query: query.into() }, Reply::Found(works.iter().map(|id| (*id).into()).collect()));
    }

    fn results(app: &App) -> Vec<&str> {
        app.search().unwrap().results(&app.lines).iter().map(|line| line.id.as_str()).collect()
    }

    #[test]
    fn a_search_narrows_every_work_to_those_found_for_the_query_as_it_is_now() {
        let mut app = app();
        app.update(Input::Search);
        assert_eq!(results(&app), ["work", "short", "long", "todo", "later"], "every Work, as the server orders them");
        assert_eq!(app.subscriptions().iter().filter(|kept| matches!(kept, Subscription::Poll(Ask::Search { .. }))).count(), 0, "a blank query asks nothing");

        app.update(Input::Write("l".into()));
        assert!(app.subscriptions().contains(&Subscription::Poll(Ask::Search { query: "l".into() })));
        found(&mut app, "l", &["later", "long"]);
        assert_eq!(results(&app), ["long", "later"]);
        app.update(Input::Write("a\n".into()));
        assert_eq!(app.search().unwrap().query, "la ", "a pasted line end is a space");
        found(&mut app, "l", &["work"]);
        assert_eq!(results(&app), ["long", "later"], "an answer to a query since changed is dropped");
        found(&mut app, "la ", &["later"]);
        assert_eq!(results(&app), ["later"]);

        for _ in 0..3 {
            app.update(Input::Erase);
        }
        assert_eq!(results(&app).len(), 5, "a query erased shows every Work again");
    }

    #[test]
    fn the_searchs_cursor_starts_at_the_top_and_stays_on_its_work_while_the_same_query_is_answered_again() {
        let mut app = app();
        let selected = |app: &App| app.search().unwrap().cursor.selected.clone();
        app.update(Input::Search);
        app.update(Input::Step(3));
        app.update(Input::Write("o".into()));
        found(&mut app, "o", &["work", "short", "long", "todo"]);
        assert_eq!(selected(&app).as_ref().map(WorkId::as_str), Some("work"));
        app.update(Input::Step(2));
        found(&mut app, "o", &["short", "long", "todo"]);
        assert_eq!(selected(&app).as_ref().map(WorkId::as_str), Some("long"));
        found(&mut app, "o", &["short", "todo"]);
        assert_eq!(selected(&app).as_ref().map(WorkId::as_str), Some("todo"), "the one below takes its row");
    }

    #[test]
    fn a_search_closed_leaves_the_list_as_it_was_and_one_visited_is_selected_in_works() {
        let mut app = app();
        app.update(Input::Tab(Tab::Inbox));
        app.update(Input::Down);
        let before = app.cursor.selected.clone();
        app.update(Input::Search);
        app.update(Input::Step(3));
        assert_eq!(app.update(Input::Close), []);
        assert_eq!((app.tab, &app.cursor.selected, &app.front), (Tab::Inbox, &before, &Front::List));

        app.lines.push(line("old", Status::Done, None));
        app.update(Input::Search);
        assert_eq!(app.update(Input::Visit("old".into())), [], "no agent starts");
        assert_eq!((app.tab, app.cursor.selected.as_ref().map(WorkId::as_str), &app.front), (Tab::Works, Some("old"), &Front::List));
        assert_eq!(app.first_open, 2, "its column is open");
    }

    #[test]
    fn what_the_app_keeps_asking_for_follows_what_it_shows() {
        let mut app = app();
        app.update(Input::Tab(Tab::Works));
        assert_eq!(app.subscriptions(), [Subscription::Poll(Ask::Overview)]);
        app.update(Input::Tab(Tab::Inbox));
        let peeks = ["x-short", "x-long"].map(|sandbox| Subscription::Poll(Ask::Peek { sandbox: sandbox.into() }));
        assert_eq!(app.subscriptions(), [[Subscription::Poll(Ask::Overview)].as_slice(), &peeks].concat(), "what the agents it waits on say");
        app.enter("x-long".into(), Workspace::Work("long".into()));
        assert_eq!(app.subscriptions().last(), Some(&Subscription::Screen("x-long".into())));
    }

    #[test]
    fn a_late_screen_is_dropped_and_the_servers_news_leaves_a_notice_alone() {
        let mut app = app();
        app.enter("x-long".into(), Workspace::Work("long".into()));
        let frame = || Frame { cols: 1, rows: 1, cells: vec![workit_protocol::Cell::default()], cursor: None, mouse: false, links: Vec::new(), scrolled: 0 };
        let copied = || vec![Event::Clipboard("late".into())];
        assert_eq!(app.receive(screen_of("x-short"), Reply::View(View { frame: frame(), events: copied(), next: 0 })), []);
        assert_eq!(app.interaction().unwrap().screen, None, "a sandbox no one interacts with");
        app.receive(screen_of("x-long"), Reply::View(View { frame: frame(), events: Vec::new(), next: 0 }));
        assert!(app.interaction().unwrap().screen.is_some());

        app.receive(Ask::Launch { workspace: Workspace::Work("todo".into()), account: None }, Reply::Refused("refused".into()));
        app.receive(Ask::Overview, Reply::Overview(Overview { desk: None, works: app.lines.clone(), limits: None }));
        assert_eq!(app.notice.as_deref(), Some("refused"), "only a person's input clears it");
    }

    #[test]
    fn a_work_let_go_over_another_column_moves_there() {
        let mut app = app();
        let todo = app.lines.iter().find(|line| line.id == "todo").unwrap().status;
        let press = |app: &mut App| app.update(Input::Click { work: "todo".into(), at: Instant::now(), on_row: true });

        press(&mut app);
        assert_eq!(app.moving(), None, "not yet over another column");
        app.update(Input::Hover(Some(Status::Processing)));
        assert_eq!(app.moving(), Some((&"todo".into(), Status::Processing)));
        app.update(Input::Hover(Some(todo)));
        assert_eq!(app.moving(), None, "back over its own column");
        assert_eq!(app.update(Input::Drop(Some(Status::Processing))), [Effect::Ask(moved("todo", Status::Processing))]);
        assert_eq!(app.dragging, None);

        let mut app = self::app();
        press(&mut app);
        assert_eq!(app.update(Input::Drop(Some(todo))), [], "let go where it is, a click");
        press(&mut app);
        assert_eq!(app.update(Input::Drop(None)), [], "let go outside the columns");
        assert_eq!(app.update(Input::Drop(Some(Status::Processing))), [], "nothing pressed");
        app.update(Input::Click { work: "todo".into(), at: Instant::now(), on_row: false });
        assert_eq!(app.update(Input::Drop(Some(Status::Processing))), [], "a folded column picks its Work, it does not drag it");
    }

    #[test]
    fn a_dropped_work_moves_at_once_and_goes_back_only_if_refused() {
        let mut app = app();
        let status = |app: &App| app.lines.iter().find(|line| line.id == "todo").unwrap().status;
        let drag = |app: &mut App| {
            app.update(Input::Click { work: "todo".into(), at: Instant::now(), on_row: true });
            app.update(Input::Drop(Some(Status::Processing)))
        };
        let before = Overview { desk: None, works: app.lines.clone(), limits: None };
        let after = Overview { works: app.lines.iter().cloned().map(|line| if line.id == "todo" { Line { status: Status::Processing, ..line } } else { line }).collect(), ..before.clone() };

        drag(&mut app);
        assert_eq!(status(&app), Status::Processing, "at once");
        app.receive(Ask::Overview, Reply::Overview(before.clone()));
        assert_eq!(status(&app), Status::Processing, "a list from before the move does not take it back");
        app.receive(Ask::Overview, Reply::Overview(after));
        app.receive(Ask::Overview, Reply::Overview(before.clone()));
        assert_eq!(status(&app), Status::Queued, "once the server showed it moved, the server's list counts");

        drag(&mut app);
        app.receive(moved("todo", Status::Processing), Reply::Refused("its agent is running".into()));
        assert_eq!((status(&app), app.notice.as_deref()), (Status::Queued, Some("its agent is running")));
    }
}