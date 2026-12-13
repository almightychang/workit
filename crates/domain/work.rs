use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use crate::{Refused, Ticket, WorkId, Works};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SandboxId(String);

/// The agent's own id for a conversation, as `claude --resume` takes it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SessionId(String);

macro_rules! text_id {
    ($id:ident) => {
        impl From<&str> for $id {
            fn from(text: &str) -> $id {
                $id(text.to_owned())
            }
        }

        impl fmt::Display for $id {
            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

text_id!(SandboxId);
text_id!(SessionId);

/// Where a request comes from; the server tells by the socket it arrives on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Actor {
    Outside,
    Inside(SandboxId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launch {
    Start(SessionId),
    Resume(SessionId),
}

/// The server's database.
#[derive(Debug, Clone, Default)]
pub struct Db {
    pub works: Works,
    pub sessions: BTreeMap<SessionId, WorkId>,
    pub to_restore: BTreeSet<SessionId>,
}

/// What exists on disk and in the host.
#[derive(Debug, Clone, Default)]
pub struct Host {
    pub workspaces: BTreeSet<WorkId>,
    pub deleting: BTreeSet<WorkId>,
    pub sandboxes: BTreeMap<SandboxId, WorkId>,
    pub running: BTreeMap<SessionId, SandboxId>,
}

/// Owns the database and the host, and handles one request at a time.
///
/// A Work is Active while it has a workspace. A sandbox runs one program in
/// a workspace, an agent session or a person's shell, and closes when that
/// program ends. A finished Work is released once its sandboxes are closed:
/// its workspace is marked for deletion, and the folder goes when
/// `finish_deleting` reports it gone.
#[derive(Debug, Clone)]
pub struct Server {
    limit: usize,
    db: Db,
    host: Host,
}

impl Server {
    pub fn new(limit: usize) -> Server {
        Server { limit, db: Db::default(), host: Host::default() }
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    // ---- Work ----

    pub fn create_work(&mut self, id: WorkId, ticket: Ticket) -> Result<(), Refused> {
        self.db.works.create(id, ticket)
    }

    /// While a session runs, only the Work's own sandboxes may change its
    /// ticket. Finishing it releases the Work if nothing holds it.
    pub fn apply(&mut self, actor: &Actor, id: WorkId, ticket: Ticket) -> Result<(), Refused> {
        self.db.works.ticket(id)?;
        if !self.is_idle(id) && !self.is_inside(actor, id) {
            return Err(Refused::Locked(id));
        }
        self.db.works.apply(id, ticket)?;
        self.settle(id);
        Ok(())
    }

    // ---- Workspace ----

    pub fn create_workspace(&mut self, id: WorkId) -> Result<(), Refused> {
        self.check_creatable(id)?;
        self.host.workspaces.insert(id);
        Ok(())
    }

    /// Closes the Work's sandboxes, ending their sessions, and marks the
    /// folder for deletion.
    pub fn delete_workspace(&mut self, id: WorkId) -> Result<(), Refused> {
        self.check_usable(id)?;
        let inside: Vec<SandboxId> = self.sandboxes_of(id).cloned().collect();
        inside.iter().for_each(|sandbox| self.close(sandbox));
        self.host.deleting.insert(id);
        Ok(())
    }

    pub fn finish_deleting(&mut self, id: WorkId) -> Result<(), Refused> {
        if !self.host.deleting.remove(&id) {
            return Err(Refused::NotDeleting(id));
        }
        self.host.workspaces.remove(&id);
        Ok(())
    }

    // ---- Sandbox ----

    /// Opens a shell for a person.
    pub fn open_sandbox(&mut self, sandbox: SandboxId, id: WorkId) -> Result<(), Refused> {
        self.check_closed(&sandbox)?;
        self.check_usable(id)?;
        self.host.sandboxes.insert(sandbox, id);
        Ok(())
    }

    pub fn close_sandbox(&mut self, sandbox: &SandboxId) -> Result<(), Refused> {
        let id = *self.host.sandboxes.get(sandbox).ok_or_else(|| Refused::UnknownSandbox(sandbox.clone()))?;
        self.close(sandbox);
        self.settle(id);
        Ok(())
    }

    // ---- Session ----

    /// The agent exits or a person stops it; its sandbox closes with it.
    pub fn stop(&mut self, session: &SessionId) -> Result<(), Refused> {
        let sandbox = self.host.running.get(session).ok_or_else(|| Refused::NotRunning(session.clone()))?;
        self.close_sandbox(&sandbox.clone())
    }

    // ---- what a person asks for ----

    /// Creates the workspace if needed, opens a sandbox and starts or
    /// resumes a session in it. The caller has checked that a resumed
    /// session's transcript still exists.
    pub fn launch(&mut self, id: WorkId, sandbox: SandboxId, launch: Launch) -> Result<(), Refused> {
        if self.host.workspaces.contains(&id) {
            self.check_usable(id)?;
        } else {
            self.check_creatable(id)?;
        }
        self.check_idle(id)?;
        self.check_closed(&sandbox)?;
        let session = match launch {
            Launch::Start(session) => {
                self.check_new(&session)?;
                session
            }
            Launch::Resume(session) => {
                let owner = *self.db.sessions.get(&session).ok_or_else(|| Refused::UnknownSession(session.clone()))?;
                if owner != id {
                    return Err(Refused::OtherWork { session, work: owner });
                }
                session
            }
        };
        self.host.workspaces.insert(id);
        self.run(session, sandbox, id);
        Ok(())
    }

    /// Resumes a session that was running when the host died, or starts
    /// `fresh` in its place when its transcript is gone. A session whose
    /// Work has no usable workspace, or is busy, stops waiting and is left
    /// for a person to launch again.
    pub fn restore(&mut self, session: &SessionId, sandbox: SandboxId, fresh: Option<SessionId>) -> Result<(), Refused> {
        if !self.db.to_restore.contains(session) {
            return Err(Refused::NotPending(session.clone()));
        }
        self.check_closed(&sandbox)?;
        let id = self.db.sessions[session];
        let resumable = self.check_usable(id).is_ok() && self.is_idle(id);
        if resumable && let Some(fresh) = &fresh {
            self.check_new(fresh)?;
        }
        self.db.to_restore.remove(session);
        if resumable {
            self.run(fresh.unwrap_or_else(|| session.clone()), sandbox, id);
        } else {
            self.settle(id);
        }
        Ok(())
    }

    // ---- what happens around the server ----

    /// The host died and the server came back: every sandbox is gone, the
    /// sessions that were running wait to be restored, and what can be
    /// released now is.
    pub fn host_dies(&mut self) {
        self.db.to_restore.extend(self.host.running.keys().cloned());
        self.host.sandboxes.clear();
        self.host.running.clear();
        let active: Vec<WorkId> = self.host.workspaces.iter().copied().collect();
        active.into_iter().for_each(|id| self.settle(id));
    }

    // ---- rules ----

    fn is_idle(&self, id: WorkId) -> bool {
        self.host.running.keys().all(|session| self.db.sessions[session] != id)
    }

    fn is_inside(&self, actor: &Actor, id: WorkId) -> bool {
        matches!(actor, Actor::Inside(sandbox) if self.host.sandboxes.get(sandbox) == Some(&id))
    }

    fn sandboxes_of(&self, id: WorkId) -> impl Iterator<Item = &SandboxId> {
        self.host.sandboxes.iter().filter(move |(_, work)| **work == id).map(|(sandbox, _)| sandbox)
    }

    fn check_creatable(&self, id: WorkId) -> Result<(), Refused> {
        if self.db.works.ticket(id)?.status.is_finished() {
            return Err(Refused::Finished(id));
        }
        if self.host.workspaces.contains(&id) {
            return Err(Refused::WorkspaceExists(id));
        }
        if self.host.workspaces.len() >= self.limit {
            return Err(Refused::LimitReached { limit: self.limit });
        }
        Ok(())
    }

    fn check_usable(&self, id: WorkId) -> Result<(), Refused> {
        if self.host.deleting.contains(&id) {
            Err(Refused::Deleting(id))
        } else if !self.host.workspaces.contains(&id) {
            Err(Refused::NoWorkspace(id))
        } else {
            Ok(())
        }
    }

    fn check_idle(&self, id: WorkId) -> Result<(), Refused> {
        if self.is_idle(id) { Ok(()) } else { Err(Refused::Busy(id)) }
    }

    fn check_closed(&self, sandbox: &SandboxId) -> Result<(), Refused> {
        if self.host.sandboxes.contains_key(sandbox) { Err(Refused::SandboxExists(sandbox.clone())) } else { Ok(()) }
    }

    fn check_new(&self, session: &SessionId) -> Result<(), Refused> {
        if self.db.sessions.contains_key(session) { Err(Refused::SessionExists(session.clone())) } else { Ok(()) }
    }

    // ---- changes ----

    fn run(&mut self, session: SessionId, sandbox: SandboxId, id: WorkId) {
        self.db.to_restore.remove(&session);
        self.db.sessions.insert(session.clone(), id);
        self.host.sandboxes.insert(sandbox.clone(), id);
        self.host.running.insert(session, sandbox);
    }

    fn close(&mut self, sandbox: &SandboxId) {
        self.host.sandboxes.remove(sandbox);
        self.host.running.retain(|_, running_in| running_in != sandbox);
    }

    /// Releases a finished Work that no sandbox and no pending restore holds.
    fn settle(&mut self, id: WorkId) {
        let held = self.sandboxes_of(id).next().is_some()
            || self.db.to_restore.iter().any(|session| self.db.sessions[session] == id);
        if self.check_usable(id).is_ok() && self.db.works.is_finished(id) && !held {
            self.host.deleting.insert(id);
        }
    }
}
