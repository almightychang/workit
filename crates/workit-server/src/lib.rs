//! The workit server, the shell around the core: an action changes the
//! state, the store keeps what changed, and the disk and the sandboxes
//! follow it.

pub mod claude;
pub mod disk;
pub mod sandbox;
mod serve;
pub mod store;
pub mod status;
pub mod terminal;
mod usage;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use disk::Disk;
use workit_core::{Refused, SandboxId, SessionId, State, WorkId, desk, refused, workspace};
use usage::Meter;
use workit_core::{Relation, RelationKind, Work};
use workit_protocol::{Agent, Frame, Line, Mouse, Overview, Workspace};
use sandbox::{Programs, Sandboxes};
use store::{Latest, Store, Text, Version, changed};
use terminal::Terminal;

pub use serve::{serve, stop};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Refused(#[from] Refused),
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error("stored {0:?} is not readable")]
    Unreadable(String),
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

/// A Work related to another, and how, read from that other Work.
#[derive(Debug, Clone, PartialEq)]
pub struct Neighbor {
    pub link: Link,
    pub id: String,
    pub status: String,
    pub title: String,
}

/// How a Work relates to its neighbor: in its history, what it derives from
/// came before and what derives into it after; in its dependencies, what it
/// is blocked by comes before and what it blocks after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Link {
    BlockedBy,
    Blocks,
    DerivesFrom,
    DerivesInto,
}

impl Link {
    pub fn name(self) -> &'static str {
        match self {
            Link::BlockedBy => "blocked-by",
            Link::Blocks => "blocks",
            Link::DerivesFrom => "derives-from",
            Link::DerivesInto => "derives-into",
        }
    }
}

pub struct Workit {
    store: Store,
    disk: Disk,
    sandboxes: Sandboxes,
    programs: Programs,
    meter: Meter,
}

impl Workit {
    /// Starts the server. Sandboxes end with the server that ran them, so
    /// whatever the last one left open is recorded as gone, and the
    /// sessions that were running resume.
    pub fn start(home: PathBuf, programs: Programs) -> Result<Workit, Error> {
        std::fs::create_dir_all(&home)?;
        let disk = Disk::new(home)?;
        let store = Store::open(disk.database().as_ref())?;
        let mut workit = Workit { store, disk, sandboxes: Sandboxes::default(), programs, meter: Meter::default() };
        workit.request(|state| workspace::restart(state, SandboxId::new))?;
        Ok(workit)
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

    /// Whether the Work's workspace holds changes git has not committed.
    pub fn is_dirty(&self, id: &WorkId) -> Result<bool, Error> {
        self.disk.is_dirty(id)
    }

    /// Removes what the disk holds for Works that are not Active, and
    /// returns the folders it could not remove; run it before making new
    /// folders, so stale ones do not pile up.
    pub fn collect_garbage(&self) -> Result<Vec<(String, Error)>, Error> {
        Ok(self.disk.collect_garbage(&self.load()?))
    }

    /// Handles one request. The clones, worktrees and sandboxes it adds are
    /// made before it commits, so a failure leaves the database as it was
    /// and ends the programs it started; the sandboxes it closes end once it
    /// has committed.
    pub fn request(&mut self, action: impl FnOnce(&mut State) -> Result<(), Refused>) -> Result<(), Error> {
        self.handle(None, action)
    }

    /// Handles a request that also writes a new version of a Work with this
    /// text, kept only if the request commits.
    pub fn request_with_text(
        &mut self,
        id: &WorkId,
        text: &Text,
        action: impl FnOnce(&mut State) -> Result<(), Refused>,
    ) -> Result<(), Error> {
        self.handle(Some((id, text)), action)
    }

    fn handle(
        &mut self,
        text: Option<(&WorkId, &Text)>,
        action: impl FnOnce(&mut State) -> Result<(), Refused>,
    ) -> Result<(), Error> {
        let pending = self.store.request(text, action)?;
        let (before, after) = (&pending.before, &pending.after);
        for (id, project) in after.projects.iter().filter(|(id, _)| !before.projects.contains_key(id)) {
            self.disk.clone_project(id, &project.url)?;
        }
        for work in after.workspaces.difference(&before.workspaces) {
            self.disk.add_worktree(&after.project_of(work)?, work)?;
        }
        let mut started = Vec::new();
        for (sandbox, work) in changed(&before.sandboxes, &after.sandboxes) {
            let project = after.project_of(work)?;
            if let Some(claude) = &self.programs.claude
                && let Err(error) = claude.trust(&self.disk.clone_of(&project))
            {
                eprintln!("workit server: trusting {project} for Claude Code: {error}");
            }
            let mounts = self.disk.mounts(&project, work)?;
            let program = self.programs.for_sandbox(before, after, sandbox, &mounts.workspace);
            started.push(self.sandboxes.start(sandbox, &mounts, &program)?);
        }
        if after.desk.sandbox != before.desk.sandbox
            && let (Some(sandbox), Some(session)) = (&after.desk.sandbox, &after.desk.session)
        {
            let mounts = self.disk.desk_mounts()?;
            if let Some(claude) = &self.programs.claude
                && let Err(error) = claude.trust(&mounts.workspace)
            {
                eprintln!("workit server: trusting the Desk for Claude Code: {error}");
            }
            let program = self.programs.for_desk(before, session, &mounts.workspace);
            started.push(self.sandboxes.start(sandbox, &mounts, &program)?);
        }
        let mut closed: Vec<SandboxId> = changed(&after.sandboxes, &before.sandboxes).map(|(sandbox, _)| sandbox.clone()).collect();
        closed.extend(before.desk.sandbox.clone().filter(|sandbox| after.desk.sandbox.as_ref() != Some(sandbox)));
        pending.commit()?;
        started.into_iter().for_each(|started| self.sandboxes.keep(started));
        closed.iter().for_each(|sandbox| self.sandboxes.end(sandbox));
        Ok(())
    }

    /// Every Work as the screens show it, the most recently changed first:
    /// its agent's last status, and what its workspace and sandboxes use as
    /// last measured.
    pub fn overview(&mut self) -> Result<Overview, Error> {
        let (state, latest) = (self.load()?, self.latest()?);
        let pids: BTreeMap<&SandboxId, u32> = state
            .sandboxes
            .keys()
            .filter_map(|sandbox| Some((sandbox, self.terminal(sandbox)?.pid?)))
            .collect();
        let uses = self.meter.processes(&pids.values().copied().collect::<Vec<_>>()).clone();
        let disks = self.meter.disks(state.workspaces.iter().map(|id| self.disk.workspace(id)).collect());
        let program = self.programs.agent.first().map(|program| program.rsplit('/').next().unwrap_or(program).to_owned());

        let mut works: Vec<_> = state.works.iter().collect();
        works.sort_by_key(|(id, _)| std::cmp::Reverse(latest.get(*id).map(|latest| latest.changed)));
        let mut lines = Vec::new();
        for (id, work) in works {
            let sandboxes: Vec<&SandboxId> = state.sandboxes.iter().filter(|(_, of)| *of == id).map(|(sandbox, _)| sandbox).collect();
            let used: Vec<_> = sandboxes.iter().filter_map(|sandbox| uses.get(pids.get(sandbox)?)).collect();
            let workspace = state.workspaces.contains(id).then(|| Workspace {
                sandboxes: sandboxes.len() as u16,
                cpu: (!used.is_empty()).then(|| used.iter().map(|used| used.cpu.unwrap_or(0)).sum()),
                memory: (!used.is_empty()).then(|| used.iter().map(|used| used.memory).sum()),
                disk: disks.get(&self.disk.workspace(id)).copied(),
            });
            let agent = state.running.get(id).map(|sandbox| self.agent(sandbox, &program)).transpose()?.flatten();
            lines.push(Line {
                id: id.to_string(),
                project: work.project.as_ref().map(|project| state.projects[project].name.to_string()),
                status: work.status,
                title: latest.get(id).map(|latest| latest.title.clone()).unwrap_or_default(),
                blocked: state.is_blocked(work),
                blocked_by: targets(work, RelationKind::BlockedBy),
                derives_from: targets(work, RelationKind::DerivesFrom),
                workspace,
                conversation: state.sessions.contains_key(id),
                agent,
            });
        }
        let desk = state.desk.sandbox.as_ref().map(|sandbox| self.agent(sandbox, &program)).transpose()?.flatten();
        Ok(Overview { desk, works: lines })
    }

    /// The agent running in the sandbox, as the screens show it.
    fn agent(&self, sandbox: &SandboxId, program: &Option<String>) -> Result<Option<Agent>, Error> {
        let Some(terminal) = self.terminal(sandbox) else { return Ok(None) };
        Ok(Some(Agent {
            sandbox: sandbox.to_string(),
            program: program.clone().unwrap_or_default(),
            running: terminal.started.elapsed().as_secs(),
            status: terminal.status()?.map(|report| workit_protocol::Report {
                status: report.status,
                ago: report.since.elapsed().as_secs(),
                seen: report.seen,
            }),
        }))
    }

    /// The Works related to this one either way, by link and then id.
    pub fn neighbors(&self, id: &WorkId) -> Result<Vec<Neighbor>, Error> {
        let (state, latest) = (self.load()?, self.latest()?);
        let outgoing = state.work(id)?.relations.iter().map(|relation| match relation {
            Relation::BlockedBy(other) => (Link::BlockedBy, other),
            Relation::DerivesFrom(other) => (Link::DerivesFrom, other),
        });
        let incoming = state.works.iter().flat_map(|(other, work)| {
            work.relations.iter().filter_map(move |relation| match relation {
                Relation::BlockedBy(target) if target == id => Some((Link::Blocks, other)),
                Relation::DerivesFrom(target) if target == id => Some((Link::DerivesInto, other)),
                _ => None,
            })
        });
        let mut links: Vec<(Link, &WorkId)> = outgoing.chain(incoming).collect();
        links.sort();
        let neighbor = |(link, other): (Link, &WorkId)| Neighbor {
            link,
            id: other.to_string(),
            status: state.works[other].status.to_string(),
            title: latest[other].title.clone(),
        };
        Ok(links.into_iter().map(neighbor).collect())
    }

    /// Runs the Work's agent in a new sandbox and names the sandbox.
    /// Runs the Desk, resuming its conversation, and returns its sandbox.
    pub fn launch_desk(&mut self) -> Result<SandboxId, Error> {
        let sandbox = SandboxId::new();
        self.request(|state| desk::launch(state, sandbox.clone(), SessionId::new()))?;
        Ok(sandbox)
    }

    pub fn launch(&mut self, id: WorkId) -> Result<SandboxId, Error> {
        let sandbox = SandboxId::new();
        self.request(|state| workspace::launch(state, id, sandbox.clone(), SessionId::new()))?;
        Ok(sandbox)
    }

    /// Ends the Work's agent; its workspace and conversation stay, so the
    /// next launch resumes it.
    pub fn stop(&mut self, id: WorkId) -> Result<(), Error> {
        self.request(|state| workspace::stop(state, id))
    }

    /// The sandbox's screen, its terminal resized to the viewer's first.
    pub fn screen(&self, sandbox: &SandboxId, cols: u16, rows: u16) -> Result<Frame, Error> {
        let terminal = self.terminal(sandbox).ok_or(refused!("sandbox {sandbox} is not open"))?;
        terminal.resize(cols, rows);
        terminal.frame()
    }

    /// The sandbox a process runs in; none for a process outside them all,
    /// a person's.
    pub fn sandbox_of(&self, pid: u32) -> Option<SandboxId> {
        self.sandboxes.holding(pid)
    }

    /// The sandbox's screen, read without counting as a person seeing it.
    pub fn peek(&self, sandbox: &SandboxId) -> Result<Frame, Error> {
        self.terminal(sandbox).ok_or(refused!("sandbox {sandbox} is not open"))?.peek()
    }

    /// Pastes the text into the sandbox's program and presses Enter.
    pub fn poke(&self, sandbox: &SandboxId, text: &str) -> Result<(), Error> {
        let terminal = self.terminal(sandbox).ok_or(refused!("sandbox {sandbox} is not open"))?;
        if !terminal.paste(text)? {
            return Err(refused!("the program in sandbox {sandbox} takes no pastes").into());
        }
        Ok(())
    }

    pub fn input(&self, sandbox: &SandboxId, bytes: Vec<u8>) -> Result<(), Error> {
        self.terminal(sandbox).ok_or(refused!("sandbox {sandbox} is not open"))?.input(bytes);
        Ok(())
    }

    pub fn mouse(&self, sandbox: &SandboxId, mouse: Mouse) -> Result<(), Error> {
        self.terminal(sandbox).ok_or(refused!("sandbox {sandbox} is not open"))?.mouse(mouse);
        Ok(())
    }

    pub fn terminal(&self, sandbox: &SandboxId) -> Option<&Terminal> {
        self.sandboxes.terminal(sandbox)
    }

    /// Waits up to `timeout` for a sandbox's program to end, and closes the
    /// sandbox if the server has not already.
    pub fn close_exited(&mut self, timeout: Duration) -> Result<Option<SandboxId>, Error> {
        let Ok(exit) = self.sandboxes.exited().recv_timeout(timeout) else { return Ok(None) };
        if self.sandboxes.is_current(&exit) {
            self.request(|state| {
                if state.desk.sandbox.as_ref() == Some(&exit.sandbox) { desk::stop(state) } else { workspace::close(state, exit.sandbox.clone()) }
            })?;
        }
        Ok(Some(exit.sandbox))
    }
}

/// The Works the Work points to with this kind of relation.
fn targets(work: &Work, kind: RelationKind) -> Vec<String> {
    work.relations.iter().filter(|relation| relation.kind() == kind).map(|relation| relation.target().to_string()).collect()
}
