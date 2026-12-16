//! The functional core: what workit knows, and the rules for changing it.
//! An action changes a `State` or refuses; it does no IO. The server stores
//! what changed and makes the disk and the sandboxes follow.

mod agent;
mod id;
pub mod project;
pub mod watch;
pub mod work;
pub mod workspace;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub use agent::{Agent, Program};
pub use id::{ProjectId, SandboxId, SessionId, Url, WorkId};
pub use project::{InvalidProjectName, Project, ProjectName};
pub use work::{Actor, Relation, RelationKind, Status, Work};

/// What the server knows. An action changes it, or refuses and is thrown
/// away.
///
/// A Work is Active while it has a workspace. A sandbox runs one program,
/// an agent or a person's shell in a Work's workspace, and closes when that
/// program ends. A finished Work is released once nothing runs in it, and
/// its folder is left for the disk to collect.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub projects: BTreeMap<ProjectId, Project>,
    pub works: BTreeMap<WorkId, Work>,
    /// Each agent's conversation, once started.
    pub sessions: BTreeMap<Agent, SessionId>,
    pub workspaces: BTreeSet<WorkId>,
    /// The agents that run, and the sandbox each runs in.
    pub running: BTreeMap<Agent, SandboxId>,
    /// A person's shells, and the Work each is open in.
    pub shells: BTreeMap<SandboxId, WorkId>,
    /// The forge threads each Work watches.
    pub links: BTreeSet<(WorkId, Url)>,
    /// What workit last saw of each watched thread.
    pub snapshots: BTreeMap<Url, watch::Snapshot>,
    /// Works done because their pull requests merged, until a person
    /// dismisses it.
    pub merged: BTreeSet<WorkId>,
}

impl State {
    pub fn work(&self, id: &WorkId) -> Result<&Work, Refused> {
        self.works.get(id).ok_or(refused!("no Work {id}"))
    }

    pub fn is_finished(&self, id: &WorkId) -> bool {
        self.works.get(id).is_some_and(|work| work.status.is_finished())
    }

    /// The Works that wait for this one and for nothing else unfinished.
    pub fn unblocked_by(&self, id: &WorkId) -> Vec<WorkId> {
        let waiting = self.works.iter().filter(|(_, work)| work.relations.contains(&Relation::BlockedBy(id.clone())));
        waiting.filter(|(_, work)| !self.is_blocked(work)).map(|(waiting, _)| waiting.clone()).collect()
    }

    /// Blocked while any of its blockers is unfinished.
    pub fn is_blocked(&self, work: &Work) -> bool {
        work.relations.iter().any(|relation| match relation {
            Relation::BlockedBy(blocker) => !self.is_finished(blocker),
            Relation::DerivesFrom(_) => false,
        })
    }

    pub fn project_named(&self, name: &ProjectName) -> Option<ProjectId> {
        self.projects.iter().find(|(_, project)| &project.name == name).map(|(id, _)| id.clone())
    }

    pub fn project_of(&self, id: &WorkId) -> Result<ProjectId, Refused> {
        self.work(id)?.project.clone().ok_or(refused!("{id} has no project to make a workspace from"))
    }

    pub fn is_idle(&self, agent: &Agent) -> bool {
        !self.running.contains_key(agent)
    }

    /// Every open sandbox and the program it runs.
    pub fn sandboxes(&self) -> BTreeMap<SandboxId, Program> {
        let agents = self.running.iter().map(|(agent, sandbox)| (sandbox.clone(), Program::Agent(agent.clone())));
        let shells = self.shells.iter().map(|(sandbox, id)| (sandbox.clone(), Program::Shell(id.clone())));
        agents.chain(shells).collect()
    }

    /// The program the sandbox runs, if it is open.
    pub fn program_in(&self, sandbox: &SandboxId) -> Option<Program> {
        self.sandboxes().remove(sandbox)
    }

    pub(crate) fn check_free(&self, sandbox: &SandboxId) -> Result<(), Refused> {
        match self.program_in(sandbox) {
            Some(_) => Err(refused!("sandbox {sandbox} is already open")),
            None => Ok(()),
        }
    }

    pub(crate) fn check_unused(&self, session: &SessionId) -> Result<(), Refused> {
        match self.sessions.values().any(|used| used == session) {
            true => Err(refused!("session {session} is already another's")),
            false => Ok(()),
        }
    }

    /// The sandboxes of the shells open in the Work.
    pub fn shells_of<'a>(&'a self, id: &'a WorkId) -> impl Iterator<Item = &'a SandboxId> {
        self.shells.iter().filter(move |(_, work)| *work == id).map(|(sandbox, _)| sandbox)
    }

    /// Kept from release by its agent or a shell running in it.
    pub fn is_held(&self, id: &WorkId) -> bool {
        !self.is_idle(&Agent::Work(id.clone())) || self.shells_of(id).next().is_some()
    }
}

/// Why the server turned a request down, for a person to read.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused(pub String);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

#[macro_export]
macro_rules! refused {
    ($($message:tt)*) => {
        $crate::Refused(format!($($message)*))
    };
}
