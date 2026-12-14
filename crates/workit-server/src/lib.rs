//! The workit server, the shell around the core: an action changes the
//! state, the store keeps what changed, and the disk and the sandboxes
//! follow it.

pub mod disk;
pub mod sandbox;
mod serve;
pub mod store;
pub mod terminal;

use std::path::PathBuf;
use std::time::Duration;

use disk::Disk;
use workit_core::{Refused, SandboxId, State, WorkId, workspace};
use sandbox::{Programs, Sandboxes};
use store::{Store, Text, Version, changed};
use terminal::Terminal;

pub use serve::serve;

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

pub struct Workit {
    store: Store,
    disk: Disk,
    sandboxes: Sandboxes,
    programs: Programs,
}

impl Workit {
    /// Starts the server. Sandboxes end with the server that ran them, so
    /// whatever the last one left open is recorded as gone, and the
    /// sessions that were running resume.
    pub fn start(home: PathBuf, programs: Programs) -> Result<Workit, Error> {
        std::fs::create_dir_all(&home)?;
        let disk = Disk::new(home)?;
        let store = Store::open(disk.database().as_ref())?;
        let mut workit = Workit { store, disk, sandboxes: Sandboxes::default(), programs };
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

    pub fn titles(&self) -> Result<std::collections::BTreeMap<WorkId, (String, jiff::civil::Date)>, Error> {
        self.store.titles()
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

    /// Handles a request that also writes a new version of a Work, from the
    /// text read at revision `read_at` (0 for a new Work), kept only if the
    /// request commits.
    pub fn request_with_text(
        &mut self,
        id: &WorkId,
        read_at: u32,
        text: &Text,
        action: impl FnOnce(&mut State) -> Result<(), Refused>,
    ) -> Result<(), Error> {
        self.handle(Some((id, read_at, text)), action)
    }

    fn handle(
        &mut self,
        text: Option<(&WorkId, u32, &Text)>,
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
            let mounts = self.disk.mounts(&after.project_of(work)?, work)?;
            started.push(self.sandboxes.start(sandbox, &mounts, &self.programs.for_sandbox(before, after, sandbox))?);
        }
        let closed: Vec<SandboxId> = changed(&after.sandboxes, &before.sandboxes).map(|(sandbox, _)| sandbox.clone()).collect();
        pending.commit()?;
        started.into_iter().for_each(|started| self.sandboxes.keep(started));
        closed.iter().for_each(|sandbox| self.sandboxes.end(sandbox));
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
            self.request(|state| workspace::close(state, exit.sandbox.clone()))?;
        }
        Ok(Some(exit.sandbox))
    }
}
