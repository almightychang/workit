//! The functional core: what workit knows, and the rules for changing it.
//! An action changes a `State` or refuses; it does no IO. The server stores
//! what changed and makes the disk and the sandboxes follow.

mod id;
pub mod project;
pub mod work;
pub mod workspace;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

pub use id::{ProjectId, SandboxId, SessionId, Url, WorkId};
pub use project::{InvalidProjectName, Project, ProjectName};
pub use work::{Actor, Relation, RelationKind, Status, Work};
pub use workspace::Launch;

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
    pub sessions: BTreeMap<SessionId, Session>,
    pub workspaces: BTreeSet<WorkId>,
    pub sandboxes: BTreeMap<SandboxId, WorkId>,
    pub running: BTreeMap<SessionId, SandboxId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub work: WorkId,
    /// It was running when the host died.
    pub awaiting_restore: bool,
}

impl State {
    pub fn work(&self, id: &WorkId) -> Result<&Work, Refused> {
        self.works.get(id).ok_or(refused!("no Work {id}"))
    }

    pub fn is_finished(&self, id: &WorkId) -> bool {
        self.works.get(id).is_some_and(|work| work.status.is_finished())
    }

    pub fn project_named(&self, name: &ProjectName) -> Option<ProjectId> {
        self.projects.iter().find(|(_, project)| &project.name == name).map(|(id, _)| id.clone())
    }

    pub fn project_of(&self, id: &WorkId) -> Result<ProjectId, Refused> {
        self.work(id)?.project.clone().ok_or(refused!("{id} has no project to make a workspace from"))
    }

    pub fn is_idle(&self, id: &WorkId) -> bool {
        self.running.keys().all(|session| &self.sessions[session].work != id)
    }

    pub fn sandboxes_of<'a>(&'a self, id: &'a WorkId) -> impl Iterator<Item = &'a SandboxId> {
        self.sandboxes.iter().filter(move |(_, work)| *work == id).map(|(sandbox, _)| sandbox)
    }

    /// Kept from release by an open sandbox or a session waiting to resume.
    pub fn is_held(&self, id: &WorkId) -> bool {
        self.sandboxes_of(id).next().is_some()
            || self.sessions.values().any(|session| &session.work == id && session.awaiting_restore)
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
