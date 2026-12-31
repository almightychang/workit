//! The functional core: what workit knows, and the rules for changing it.
//! An action changes a `State` or refuses; it does no IO. The server stores
//! what changed and makes the disk and the sandboxes follow.

pub mod account;
mod agent;
pub mod desk;
pub mod document;
mod id;
pub mod inbox;
pub mod lifecycle;
pub mod project;
mod sandbox;
pub mod watch;
pub mod work;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub use account::AccountName;
pub use agent::Agent;
pub use id::{ProjectId, SandboxId, SessionId, Url, WorkId, Workspace};
pub use project::{InvalidProjectName, Project, ProjectName};
pub use sandbox::{Fresh, Program, Sandbox, Sandboxes};
pub use work::{Actor, Relation, RelationKind, Status, Work};

/// What the server knows. An action changes it, or refuses and is thrown
/// away.
///
/// A workspace is a folder, and a sandbox confines one program to it, an
/// agent or a shell: none of them knows of Works. A Work knows its own
/// workspace, and is Active while that is open. A finished Work is released
/// once nothing runs in it, and its folder is left for the disk to collect.
#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub projects: BTreeMap<ProjectId, Project>,
    pub works: BTreeMap<WorkId, Work>,
    /// The workspaces whose folder is there.
    pub open: BTreeSet<Workspace>,
    /// The agents once begun, one for a workspace, and the shells that run.
    pub sandboxes: Sandboxes,
    /// The forge threads each Work watches.
    pub links: BTreeSet<(WorkId, Url)>,
    /// What workit last saw of each watched thread.
    pub snapshots: BTreeMap<Url, watch::Snapshot>,
    /// What a person is to check on each Work.
    pub inbox: inbox::Inbox,
    /// The documents each Work keeps; the server keeps their text.
    pub documents: BTreeSet<document::Reference>,
}

/// The Desk's workspace is open from the start.
impl Default for State {
    fn default() -> State {
        State {
            projects: BTreeMap::new(),
            works: BTreeMap::new(),
            open: BTreeSet::from([desk::workspace()]),
            sandboxes: BTreeMap::new(),
            links: BTreeSet::new(),
            snapshots: BTreeMap::new(),
            inbox: inbox::Inbox::new(),
            documents: BTreeSet::new(),
        }
    }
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

    /// The sandbox while its program runs.
    pub fn running(&self, id: &SandboxId) -> Result<&Sandbox, Refused> {
        self.sandboxes.get(id).filter(|sandbox| sandbox.is_running()).ok_or(refused!("sandbox {id} is not open"))
    }

    /// The sandboxes whose program runs.
    pub fn all_running(&self) -> impl Iterator<Item = (&SandboxId, &Sandbox)> {
        self.sandboxes.iter().filter(|(_, sandbox)| sandbox.is_running())
    }

    /// The sandboxes whose program runs in the workspace.
    pub fn running_in<'a>(&'a self, workspace: &'a Workspace) -> impl Iterator<Item = (&'a SandboxId, &'a Sandbox)> {
        self.all_running().filter(move |(_, sandbox)| sandbox.workspace == *workspace)
    }

    /// The workspace's agent, once begun, and the sandbox that is its.
    pub fn agent_in(&self, workspace: &Workspace) -> Option<(&SandboxId, &Agent)> {
        let there = self.sandboxes.iter().filter(|(_, sandbox)| sandbox.workspace == *workspace);
        there.filter_map(|(id, sandbox)| Some((id, sandbox.agent()?))).next()
    }

    /// The shells open in the workspace.
    pub fn shells_in<'a>(&'a self, workspace: &'a Workspace) -> impl Iterator<Item = &'a SandboxId> {
        self.running_in(workspace).filter(|(_, sandbox)| sandbox.agent().is_none()).map(|(id, _)| id)
    }

    /// Whether the Work's agent runs.
    pub fn is_running(&self, id: &WorkId) -> bool {
        self.agent_in(&id.workspace()).is_some_and(|(_, agent)| agent.is_running)
    }

    /// The Active Works.
    pub fn active(&self) -> impl Iterator<Item = &WorkId> {
        self.works.keys().filter(|id| self.is_active(id))
    }

    pub fn is_active(&self, id: &WorkId) -> bool {
        self.open.contains(&id.workspace())
    }

    /// The Work whose workspace it is; none for the Desk's.
    pub fn work_in(&self, workspace: &Workspace) -> Option<&WorkId> {
        self.works.keys().find(|id| id.workspace() == *workspace)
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
