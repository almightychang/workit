//! The workit server, the shell around the core: an action changes the
//! state, the store keeps what changed, and the disk and the sandboxes
//! follow it.

mod action;

/// Writes a line to the server's log, the time first.
#[macro_export]
macro_rules! log {
    ($($line:tt)*) => { $crate::log_line(format_args!($($line)*)) };
}

pub fn log_line(line: std::fmt::Arguments) {
    eprintln!("{} workit server: {line}", jiff::Timestamp::now());
}

pub mod disk;
mod doctor;
mod event;
mod limits;
mod read;
pub mod sandbox;
mod serve;
pub mod store;
pub mod status;
pub mod terminal;
mod usage;
pub mod watch;
mod workspace;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use disk::Disk;
use workit_agent::{Accounts, Harness};
use workit_core::document::{self, Reference};
use workit_core::{Account, Actor, Agent, Program, Project, ProjectId, ProjectName, Refused, SandboxId, State, Url, WorkId, Workspace, refused};
use limits::Limits;
use usage::Meter;
use workit_core::{RelationKind, Work};
use jiff::{Timestamp, ZonedDateTime};
use workit_protocol::{Edit, Frame, Input, Limit, Line, Notice, Overview, Usage, View};
use sandbox::{Programs, Sandboxes};
use store::{Document, Latest, Seen, Store, Text, Version, changed};
use terminal::Terminal;
use watch::Watcher;
use workit_core::watch::{self as forge, Change, Effect};
use workspace::Workspaces;

/// A new Work's body: where it stands, what it is for, how to know it is
/// done, and what was decided and verified on the way.
const WORK: &str = include_str!("work.md");

pub use action::{Action, Fresh};
pub use event::{Ended, Event};
pub use serve::{serve, stop};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Refused(#[from] Refused),
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error(transparent)]
    Migration(#[from] rusqlite_migration::Error),
    #[error("{0} holds a database this workit cannot open: {1}")]
    Database(PathBuf, String),
    #[error("a stored row is not readable: {0}")]
    Row(#[from] serde_rusqlite::Error),
    #[error("the database does not match the state: {0}")]
    Diverged(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("{0:?} is not valid UTF-8")]
    Path(PathBuf),
    #[error("git {args} failed: {stderr}")]
    Git { args: String, stderr: String },
    #[error("another server is running")]
    Running,
    #[error("terminal: {0}")]
    Pty(String),
    #[error("terminal screen: {0}")]
    Screen(#[from] libghostty_vt::error::Error),
}

pub struct Workit {
    store: Store,
    disk: Disk,
    workspaces: Workspaces,
    sandboxes: Sandboxes,
    programs: Programs,
    meter: Meter,
    limits: Limits,
    watcher: Watcher,
    inbox: Sender<Event>,
    events: Receiver<Event>,
}

impl Workit {
    /// Starts the server. Sandboxes end with the server that ran them, so
    /// whatever the last one left open is recorded as gone, and the
    /// sessions that were running resume.
    pub fn start(home: PathBuf, programs: Programs) -> Result<Workit, Error> {
        std::fs::create_dir_all(&home)?;
        let disk = Disk::new(home)?;
        let store = Store::open(disk.database().as_ref())?;
        let state = store.load()?;
        for (folder, error) in disk.collect_clones(&state) {
            crate::log!("could not remove {folder}: {error}");
        }
        let (inbox, events) = mpsc::channel();
        let workspaces = Workspaces::new(disk.workspaces(), &state.workspaces, inbox.clone())?;
        let sandboxes = Sandboxes::new(inbox.clone());
        let watcher = Watcher::new(inbox.clone());
        let limits = Limits::new(programs.accounts.user_home.clone());
        let mut workit = Workit { store, disk, workspaces, sandboxes, programs, meter: Meter::default(), limits, watcher, inbox, events };
        for (id, sandbox) in state.running() {
            let agent = &state.agents[id];
            if let Err(gone) = workit.programs.accounts.agent(&agent.account) {
                log!("{}'s agent does not run again: {gone}", agent.workspace);
                workit.request(Action::SandboxExited(sandbox.clone()))?;
            }
        }
        let sandboxes = workit.load()?.running().map(|(agent, _)| (agent.clone(), SandboxId::new())).collect();
        workit.request(Action::ServerRestarted { sandboxes })?;
        Ok(workit)
    }

    pub(crate) fn accounts(&self) -> &Accounts {
        &self.programs.accounts
    }

    pub fn load(&self) -> Result<State, Error> {
        self.store.load()
    }

    /// The Work's current revision and text.
    pub fn text(&self, id: &WorkId) -> Result<(u32, Text), Error> {
        self.store.text(id)
    }

    /// Every version of the Work, oldest first.
    pub fn versions(&self, id: &WorkId) -> Result<Vec<Version>, Error> {
        self.store.versions(id)
    }

    pub fn latest(&self) -> Result<BTreeMap<WorkId, Latest>, Error> {
        self.store.latest()
    }

    /// The Work's documents, by name.
    pub fn documents(&self, id: &WorkId) -> Result<Vec<Document>, Error> {
        self.store.documents(id)
    }

    /// Refuses while the Work's workspace holds uncommitted changes, which
    /// finishing or releasing it would drop.
    pub fn check_committed(&self, id: &WorkId) -> Result<(), Error> {
        if self.load()?.workspaces.contains(id) && self.workspaces.is_dirty(id)? {
            return Err(refused!("{id} has uncommitted changes in its workspace; commit them, or drop them with git, first").into());
        }
        Ok(())
    }

    /// Clones the repository as a project of that name.
    pub fn add_project(&mut self, name: &str, url: &str) -> Result<(), Error> {
        let name = name.parse().map_err(|error| refused!("{error}"))?;
        self.request(Action::AddProject { id: ProjectId::new(), project: Project { name, url: url.into() } })
    }

    /// Makes a Work with an empty brief to fill in, and returns its id.
    pub fn create(&mut self, title: String, project: &str) -> Result<WorkId, Error> {
        check_one_line(&title)?;
        let (id, work) = (WorkId::new(), Work::new(project_named(&self.load()?, project)?));
        let text = Text { title, created: ZonedDateTime::now().date(), body: WORK.into() };
        self.request(Action::CreateWork { id: id.clone(), work, text })?;
        Ok(id)
    }

    /// Keeps the text as the Work's document.
    pub fn write_document(&mut self, actor: Actor, document: Reference, text: Vec<u8>) -> Result<(), Error> {
        self.request(Action::Document { actor, document, text: Some(document::text(text)?) })
    }

    pub fn delete_document(&mut self, actor: Actor, document: Reference) -> Result<(), Error> {
        self.request(Action::Document { actor, document, text: None })
    }

    /// Sets what the edit gives of the Work, as a new version of it.
    pub fn edit(&mut self, actor: Actor, id: WorkId, edit: Edit) -> Result<(), Error> {
        let state = self.load()?;
        let mut work = state.work(&id)?.clone();
        let (_, mut text) = self.text(&id)?;
        if let Some(status) = edit.status {
            work.status = status;
        }
        if let Some(name) = edit.project {
            work.project = project_named(&state, &name)?;
        }
        if let Some(title) = edit.title {
            check_one_line(&title)?;
            text.title = title;
        }
        if let Some(ids) = edit.blocked_by {
            set_relations(&mut work, RelationKind::BlockedBy, ids);
        }
        if let Some(ids) = edit.derives_from {
            set_relations(&mut work, RelationKind::DerivesFrom, ids);
        }
        if let Some(brief) = edit.brief {
            text.body = brief;
        }
        if work.status.is_finished() && !state.is_finished(&id) {
            self.check_committed(&id)?;
        }
        self.request(Action::Apply { actor, id, work, text })
    }

    /// Ends the Work's workspace, refused while it holds uncommitted changes.
    pub fn release(&mut self, id: WorkId) -> Result<(), Error> {
        self.check_committed(&id)?;
        self.request(Action::Release(id))
    }


    /// Handles one request. The clones, workspaces and sandboxes it adds are
    /// made before it commits, so a failure leaves the database as it was
    /// and ends the programs it started; the sandboxes it closes end once it
    /// has committed, and the workspaces it ends wait to be deleted.
    pub fn request(&mut self, action: Action) -> Result<(), Error> {
        self.request_opening(action, None)
    }

    /// Carries out the request; an agent it starts reads `first` before
    /// anything else.
    fn request_opening(&mut self, action: Action, first: Option<&str>) -> Result<(), Error> {
        let pending = self.store.request(action)?;
        let (before, after) = (&pending.before, &pending.after);
        let (was_open, open) = (before.sandboxes(), after.sandboxes());
        let accounts = &self.programs.accounts;
        let mut opening = Vec::new();
        for (sandbox, program) in changed(&was_open, &open) {
            let agent = match program {
                Program::Agent(id) => {
                    let agent = after.agent(id)?;
                    Some((id, agent, accounts.terminal_agent(&agent.account)?))
                }
                Program::Shell(_) => None,
            };
            opening.push((sandbox, after.workspace_of(program), agent));
        }
        for (id, project) in after.projects.iter().filter(|(id, _)| !before.projects.contains_key(id)) {
            self.disk.clone_project(id, &project.url)?;
        }
        for work in after.workspaces.difference(&before.workspaces) {
            self.workspaces.make(&self.disk.clone_of(&after.work(work)?.project), work)?;
        }
        let mut started = Vec::new();
        for (sandbox, workspace, agent) in opening {
            let (mounts, repository) = match workspace.work() {
                Some(work) => {
                    let project = &after.work(work)?.project;
                    (self.disk.mounts(project, self.workspaces.folder(work))?, self.disk.clone_of(project))
                }
                None => {
                    let mounts = self.disk.desk_mounts()?;
                    let folder = mounts.workspace.clone();
                    (mounts, folder)
                }
            };
            let account = agent.as_ref().map(|(_, agent, _)| &agent.account);
            if let Err(error) = accounts.trust(account, &repository) {
                crate::log!("having agents trust {repository}: {error}");
            }
            if let Some(Err(error)) = account.map(|account| accounts.share_settings(account)) {
                crate::log!("sharing settings: {error}");
            }
            let command = match &agent {
                Some((id, agent, terminal_agent)) => {
                    let begun = before.agents.contains_key(id);
                    sandbox::conversation(terminal_agent.as_ref(), agent, begun, after.projects.is_empty(), &mounts.workspace, first)
                }
                None => self.programs.shell.clone(),
            };
            started.push(self.sandboxes.start(sandbox, &mounts, &accounts.access(account), &command)?);
        }
        let closed: Vec<SandboxId> = changed(&open, &was_open).map(|(sandbox, _)| sandbox.clone()).collect();
        let ended: Vec<(String, WorkId)> = before
            .workspaces
            .difference(&after.workspaces)
            .map(|work| Ok((self.disk.clone_of(&before.work(work)?.project), work.clone())))
            .collect::<Result<_, Error>>()?;
        pending.commit()?;
        started.into_iter().for_each(|started| self.sandboxes.keep(started));
        closed.iter().for_each(|sandbox| self.sandboxes.end(sandbox));
        ended.into_iter().for_each(|(clone, work)| self.workspaces.discard(clone, work));
        Ok(())
    }

    /// Every Work as the screens show it, the most recently changed first:
    /// its agent's last status, and what its workspace and sandboxes use as
    /// last measured.
    pub fn overview(&mut self) -> Result<Overview, Error> {
        let (state, latest) = (self.load()?, self.latest()?);
        let open = state.sandboxes();
        let pids: BTreeMap<&SandboxId, u32> = open
            .keys()
            .filter_map(|sandbox| Some((sandbox, self.terminal(sandbox)?.pid?)))
            .collect();
        let uses = self.meter.processes(&pids.values().copied().collect::<Vec<_>>()).clone();
        let disks = self.meter.disks(state.workspaces.iter().map(|id| self.workspaces.folder(id)).collect());

        let mut works: Vec<_> = state.works.iter().collect();
        works.sort_by_key(|(id, _)| std::cmp::Reverse(latest.get(*id).map(|latest| latest.changed)));
        let mut lines = Vec::new();
        for (id, work) in works {
            let sandboxes: Vec<&SandboxId> = open.iter().filter(|(_, program)| state.workspace_of(program).work() == Some(id)).map(|(sandbox, _)| sandbox).collect();
            let used: Vec<_> = sandboxes.iter().filter_map(|sandbox| uses.get(pids.get(sandbox)?)).collect();
            let workspace = state.workspaces.contains(id).then(|| Usage {
                sandboxes: sandboxes.len() as u16,
                cpu: (!used.is_empty()).then(|| used.iter().map(|used| used.cpu.unwrap_or(0)).sum()),
                memory: (!used.is_empty()).then(|| used.iter().map(|used| used.memory).sum()),
                disk: disks.get(&self.workspaces.folder(id)).copied(),
            });
            let agent = state.agent_in(&Workspace::Work(id.clone())).map(|(_, agent)| agent);
            lines.push(Line {
                id: id.clone(),
                project: state.projects[&work.project].name.to_string(),
                status: work.status,
                title: latest.get(id).map(|latest| latest.title.clone()).unwrap_or_default(),
                blocked: state.is_blocked(work),
                blocked_by: targets(work, RelationKind::BlockedBy),
                derives_from: targets(work, RelationKind::DerivesFrom),
                workspace,
                conversation: agent.is_some(),
                agent: self.shown(agent)?,
                shells: state.shells_of(id).cloned().collect(),
                inbox: state.inbox.get(id).map(|notice| Notice {
                    ago: Timestamp::now().duration_since(notice.updated).as_secs().max(0).unsigned_abs(),
                    finished: notice.finished,
                    updates: notice.updates.iter().map(|(thread, change)| (thread.to_string(), change.clone())).collect(),
                }),
                threads: threads(&state, id),
            });
        }
        let desk = self.shown(state.agent_in(&Workspace::Desk).map(|(_, agent)| agent))?;
        Ok(Overview { desk, works: lines, limits: self.limits() })
    }

    pub fn search(&self, query: &str) -> Result<Vec<WorkId>, Error> {
        self.store.search(query)
    }

    /// The Claude account's limits as last answered, but those that reset
    /// since, whose use is no longer known.
    fn limits(&mut self) -> Option<Vec<Limit>> {
        let now = Timestamp::now();
        let unreset = self.limits.read()?.into_iter().filter(|window| window.resets.is_none_or(|resets| resets > now));
        let resets_in = |resets: Timestamp| resets.duration_since(now).as_secs().unsigned_abs();
        Some(unreset.map(|window| Limit { name: window.name, used: window.used, resets_in: window.resets.map(resets_in) }).collect())
    }

    /// The Work's brief as its latest version left it, and its documents,
    /// for a person to read.
    pub fn brief(&self, id: &WorkId) -> Result<workit_protocol::Brief, Error> {
        let (revision, text) = self.text(id)?;
        let documents = self.documents(id)?.into_iter().map(|document| workit_protocol::Document { name: document.name.to_string(), text: document.text });
        Ok(workit_protocol::Brief { revision, created: text.created.to_string(), body: text.body, documents: documents.collect() })
    }

    /// The agent as the screens show it, while it runs.
    fn shown(&self, agent: Option<&Agent>) -> Result<Option<workit_protocol::Agent>, Error> {
        let Some(Agent { account, sandbox: Some(sandbox), .. }) = agent else { return Ok(None) };
        let Some(terminal) = self.terminal(sandbox) else { return Ok(None) };
        Ok(Some(workit_protocol::Agent {
            sandbox: sandbox.clone(),
            account: account.clone(),
            running: terminal.started.elapsed().as_secs(),
            status: terminal.handle.status()?.map(|report| workit_protocol::Report {
                status: report.status,
                ago: report.since.elapsed().as_secs(),
                seen: report.seen,
            }),
        }))
    }

    /// Runs the workspace's agent, resuming its conversation or beginning
    /// one on the account, and returns its sandbox.
    pub fn launch(&mut self, workspace: Workspace, account: Option<Account>) -> Result<SandboxId, Error> {
        let sandbox = SandboxId::new();
        self.request(Self::launching(workspace, account, sandbox.clone()))?;
        Ok(sandbox)
    }

    fn launching(workspace: Workspace, account: Option<Account>, sandbox: SandboxId) -> Action {
        Action::Launch { workspace, account, fresh: Fresh::on(Harness::DEFAULT.own_account()), sandbox }
    }

    /// Gives the Work's agent the text: typed in if it runs, its first
    /// message if not.
    fn tell(&mut self, work: WorkId, text: &str) -> Result<(), Error> {
        let workspace = Workspace::Work(work);
        match self.load()?.agent_in(&workspace) {
            Some((_, Agent { sandbox: Some(sandbox), .. })) => self.poke(sandbox, text),
            _ => self.request_opening(Self::launching(workspace, None, SandboxId::new()), Some(text)),
        }
    }

    /// Ends the workspace's agent; a Work's workspace and every conversation
    /// stay, so the next launch resumes it.
    pub fn stop(&mut self, workspace: Workspace) -> Result<(), Error> {
        let agent = self.load()?.agent_in(&workspace).map(|(id, _)| id.clone()).ok_or(refused!("{workspace} has no agent"))?;
        self.request(Action::Stop(agent))
    }

    /// Opens a person's shell in the Work's workspace and returns its sandbox.
    pub fn open_shell(&mut self, id: WorkId) -> Result<SandboxId, Error> {
        let sandbox = SandboxId::new();
        self.request(Action::OpenShell { sandbox: sandbox.clone(), work: id })?;
        Ok(sandbox)
    }

    /// The sandbox's screen, its terminal resized to the viewer's first,
    /// and what its program did after `since`. A person sees its agent.
    pub fn screen(&mut self, sandbox: &SandboxId, cols: u16, rows: u16, since: Option<u64>) -> Result<View, Error> {
        let terminal = self.terminal(sandbox).ok_or(refused!("sandbox {sandbox} is not open"))?;
        terminal.handle.resize(cols, rows);
        let view = terminal.handle.view(since)?;
        self.attend(sandbox)?;
        Ok(view)
    }

    /// A person attends to the sandbox's agent: its Work's news is checked.
    pub fn attend(&mut self, sandbox: &SandboxId) -> Result<(), Error> {
        if self.store.has_news(sandbox)? {
            self.request(Action::Attend(sandbox.clone()))?;
        }
        Ok(())
    }

    /// The sandbox's program ended a turn.
    pub fn turn_ended(&mut self, sandbox: SandboxId) -> Result<(), Error> {
        self.request(Action::TurnEnded { sandbox, at: Timestamp::now() })
    }

    /// The sandbox a process runs in; none for a process outside them all,
    /// a person's.
    pub fn sandbox_of(&self, pid: u32) -> Option<SandboxId> {
        self.sandboxes.holding(pid)
    }

    /// The sandbox's screen, read without counting as a person seeing it.
    pub fn peek(&self, sandbox: &SandboxId) -> Result<Frame, Error> {
        self.terminal(sandbox).ok_or(refused!("sandbox {sandbox} is not open"))?.handle.peek()
    }

    /// Pokes the sandbox with a message that names who sent it first, so an
    /// agent can answer with a poke of its own.
    pub fn pass_on(&self, sender: Option<SandboxId>, sandbox: &SandboxId, message: &str) -> Result<(), Error> {
        let sender = sender.map_or("outside".into(), |sender| sender.to_string());
        self.poke(sandbox, &format!("# workit poke from {sender}\n\n{message}"))?;
        crate::log!("{sender} poked {sandbox}");
        Ok(())
    }

    /// Pastes the text into the sandbox's program and presses Enter: an agent
    /// reads it, a shell runs it.
    pub fn poke(&self, sandbox: &SandboxId, text: &str) -> Result<(), Error> {
        let terminal = self.terminal(sandbox).ok_or(refused!("sandbox {sandbox} is not open"))?;
        if !terminal.handle.paste(text)? {
            return Err(refused!("the program in sandbox {sandbox} takes no pastes").into());
        }
        Ok(())
    }

    pub fn input(&self, sandbox: &SandboxId, bytes: Vec<u8>) -> Result<(), Error> {
        self.terminal(sandbox).ok_or(refused!("sandbox {sandbox} is not open"))?.handle.input(bytes);
        Ok(())
    }

    pub fn send(&self, sandbox: &SandboxId, input: Input) -> Result<(), Error> {
        self.terminal(sandbox).ok_or(refused!("sandbox {sandbox} is not open"))?.handle.send(input);
        Ok(())
    }

    pub fn terminal(&self, sandbox: &SandboxId) -> Option<&Terminal> {
        self.sandboxes.terminal(sandbox)
    }

    /// The open sandboxes' terminals, for the connections to reach directly.
    pub fn terminals(&self) -> sandbox::Terminals {
        self.sandboxes.reachable()
    }

    /// Where clients' requests and the ends of the server's own work go, for
    /// the event loop thread to take one at a time.
    pub fn inbox(&self) -> Sender<Event> {
        self.inbox.clone()
    }

    /// The next event, waiting for it at most `patience`, or for ever.
    /// While it waits, the server starts the work that falls due.
    pub fn next(&mut self, patience: Option<Duration>) -> Option<Event> {
        let deadline = patience.map(|patience| Instant::now() + patience);
        loop {
            let now = Instant::now();
            let store = &self.store;
            let due = [self.workspaces.collect(now), self.watcher.look(now, || store.load())];
            let wait = due.into_iter().chain([deadline.map(|deadline| deadline.saturating_duration_since(now))]).flatten().min();
            let Some(wait) = wait else { return Some(self.events.recv().expect("the server holds its own inbox")) };
            match self.events.recv_timeout(wait) {
                Ok(event) => return Some(event),
                Err(RecvTimeoutError::Timeout) if deadline.is_some_and(|deadline| Instant::now() >= deadline) => return None,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => unreachable!("the server holds its own inbox"),
            }
        }
    }

    /// Takes in work that ended outside the event loop thread: a sandbox
    /// whose program ended closes, unless the server already closed it.
    pub fn handle(&mut self, ended: Ended) -> Result<(), Error> {
        match ended {
            Ended::Program(exit) if self.sandboxes.is_current(&exit) => self.request(Action::SandboxExited(exit.sandbox)),
            Ended::Program(_) => Ok(()),
            Ended::Deleted(work) => {
                self.workspaces.deleted(&work);
                Ok(())
            }
            Ended::Looked(looked) => {
                let seen = self.watcher.looked(looked);
                self.take_in(seen)
            }
        }
    }

    /// Links the pull requests found on Works' branches, keeps what the
    /// threads seen are now, and carries out what the core makes of it.
    pub fn take_in(&mut self, seen: watch::Seen) -> Result<(), Error> {
        for failure in &seen.failed {
            crate::log!("looking at a forge: {failure}");
        }
        let links = self.load()?.links;
        for (work, thread) in seen.found.into_iter().filter(|link| !links.contains(link)) {
            self.request(Action::Link { work, thread })?;
            self.watcher.soon();
        }
        let before = self.load()?;
        for (thread, snapshot) in seen.snapshots {
            self.request(Action::ThreadObserved { thread, snapshot })?;
        }
        let after = self.load()?;
        let mut analyses: BTreeMap<WorkId, Vec<(Url, Change)>> = BTreeMap::new();
        for effect in forge::effects(&before, &after) {
            match effect {
                Effect::Finish { work, updates } => {
                    if self.finish(&work).is_err() && !updates.is_empty() {
                        analyses.entry(work).or_default().extend(updates);
                    }
                }
                Effect::Analyze { work, thread, change } => analyses.entry(work).or_default().push((thread, change)),
            }
        }
        for (work, updates) in analyses {
            let message = forge::message(&self.load()?, &work, &updates);
            self.request(Action::ThreadsChanged { work: work.clone(), updates, at: Timestamp::now() })?;
            self.tell(work.clone(), &message).unwrap_or_else(|error| crate::log!("telling {work}'s agent: {error}"));
        }
        Ok(())
    }

    /// Marks the Work done for its threads, refused while its workspace holds
    /// uncommitted changes or its agent runs.
    fn finish(&mut self, id: &WorkId) -> Result<(), Error> {
        self.check_committed(id)?;
        self.request(Action::Finish { id: id.clone(), at: Timestamp::now() })
    }

    /// A person took the Work out of the Inbox.
    pub fn dismiss(&mut self, work: WorkId) -> Result<(), Error> {
        self.request(Action::Dismiss(work))
    }

    /// The Work watches the issue or pull request at `url` from now on, and
    /// it is looked at soon. Returns its thread.
    pub fn watch(&mut self, work: WorkId, url: &str) -> Result<Url, Error> {
        let thread = watch::thread(url)?;
        self.request(Action::Link { work, thread: thread.clone() })?;
        self.watcher.soon();
        Ok(thread)
    }

    pub fn unwatch(&mut self, work: WorkId, url: &str) -> Result<(), Error> {
        let thread = watch::thread(url)?;
        self.request(Action::Unlink { work, thread })
    }

    /// What changed on the threads the Work watches, oldest first.
    pub fn changes(&self, work: &WorkId) -> Result<Vec<Seen>, Error> {
        self.store.changes(work)
    }
}

/// The issues and pull requests the Work watches, as last seen; an address
/// the forge would not read is left out.
fn threads(state: &State, id: &WorkId) -> Vec<workit_protocol::Thread> {
    let watched = state.links.iter().filter(|(work, _)| work == id).map(|(_, url)| url);
    let read = watched.filter_map(|url| Some((url, url.to_string().parse::<workit_forge::Thread>().ok()?)));
    read.map(|(url, thread)| {
        let seen = state.snapshots.get(url);
        workit_protocol::Thread {
            url: url.to_string(),
            reference: thread.reference(),
            pull: thread.kind == workit_forge::Kind::PullRequest,
            number: thread.number,
            state: seen.map(|seen| seen.state),
            checks: seen.and_then(|seen| seen.checks),
            title: seen.map(|seen| seen.title.clone()),
        }
    })
    .collect()
}

fn check_one_line(title: &str) -> Result<(), Refused> {
    if title.contains('\n') { Err(refused!("a title is one line")) } else { Ok(()) }
}

fn project_named(state: &State, name: &str) -> Result<ProjectId, Refused> {
    let name: ProjectName = name.parse().map_err(|error| refused!("{error}"))?;
    state.project_named(&name).ok_or(refused!("no project named {name}"))
}

/// Replaces the Work's relations of one kind.
fn set_relations(work: &mut Work, kind: RelationKind, ids: Vec<WorkId>) {
    work.relations.retain(|existing| existing.kind() != kind);
    work.relations.extend(ids.into_iter().map(|id| kind.to(id)));
}

/// The Works the Work points to with this kind of relation.
fn targets(work: &Work, kind: RelationKind) -> Vec<WorkId> {
    work.relations.iter().filter(|relation| relation.kind() == kind).map(|relation| relation.target().clone()).collect()
}
