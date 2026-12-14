//! The functional core: what workit knows, and the rules for changing it.
//! An action changes a `State` or refuses; it does no IO. The server stores
//! what changed and makes the disk and the sandboxes follow.

pub mod desk;
mod id;
pub mod project;
pub mod work;
pub mod workspace;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub use desk::Desk;
pub use id::{ProjectId, SandboxId, SessionId, Url, WorkId};
pub use project::{InvalidProjectName, Project, ProjectName};
pub use work::{Actor, Relation, RelationKind, Status, Work};

/// What the server knows. An action changes it, or refuses and is thrown
/// away.
///
/// A Work is Active while it has a workspace. A sandbox runs one program in
/// a workspace, an agent session or a person's shell, and closes when that
/// program ends. A finished Work is released once nothing holds it, and its
/// folder is left for the disk to collect.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct State {
    pub projects: BTreeMap<ProjectId, Project>,
    pub works: BTreeMap<WorkId, Work>,
    /// Each Work's agent conversation, once started.
    pub sessions: BTreeMap<WorkId, SessionId>,
    pub workspaces: BTreeSet<WorkId>,
    pub sandboxes: BTreeMap<SandboxId, WorkId>,
    /// Works whose agent runs, and the sandbox it runs in.
    pub running: BTreeMap<WorkId, SandboxId>,
    pub desk: Desk,
}

impl State {
    pub fn work(&self, id: &WorkId) -> Result<&Work, Refused> {
        self.works.get(id).ok_or(refused!("no Work {id}"))
    }

    pub fn is_finished(&self, id: &WorkId) -> bool {
        self.works.get(id).is_some_and(|work| work.status.is_finished())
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

    pub fn is_idle(&self, id: &WorkId) -> bool {
        !self.running.contains_key(id)
    }

    pub fn sandboxes_of<'a>(&'a self, id: &'a WorkId) -> impl Iterator<Item = &'a SandboxId> {
        self.sandboxes.iter().filter(move |(_, work)| *work == id).map(|(sandbox, _)| sandbox)
    }

    /// Refuses a sandbox id already open, a Work's or the Desk's.
    pub(crate) fn check_free(&self, sandbox: &SandboxId) -> Result<(), Refused> {
        let open = self.sandboxes.contains_key(sandbox) || self.desk.sandbox.as_ref() == Some(sandbox);
        if open { Err(refused!("sandbox {sandbox} is already open")) } else { Ok(()) }
    }

    /// Refuses a session id that is already a Work's or the Desk's conversation.
    pub(crate) fn check_unused(&self, session: &SessionId) -> Result<(), Refused> {
        let used = self.sessions.values().any(|used| used == session) || self.desk.session.as_ref() == Some(session);
        if used { Err(refused!("session {session} is already another's")) } else { Ok(()) }
    }

    /// Kept from release by an open sandbox.
    pub fn is_held(&self, id: &WorkId) -> bool {
        self.sandboxes_of(id).next().is_some()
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
