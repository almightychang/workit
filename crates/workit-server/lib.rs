//! The workit server: the domain decides, the store keeps what it decided,
//! the disk holds the clones and worktrees it decided on, and the sandboxes
//! run the programs it opened them for.

pub mod disk;
pub mod domain;
pub mod sandbox;
pub mod store;
pub mod terminal;

use std::path::PathBuf;
use std::time::Duration;

use disk::Disk;
use domain::{Change, Refused, SandboxId, Server, SessionId};
use sandbox::{Programs, Sandboxes};
use store::Store;
use terminal::Terminal;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Refused(#[from] Refused),
    #[error(transparent)]
    Sql(#[from] rusqlite::Error),
    #[error("stored {0:?} is not readable")]
    Unreadable(String),
    #[error("the database does not match the server at {0:?}")]
    Diverged(Change),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("{0:?} is not valid UTF-8")]
    Path(PathBuf),
    #[error("git {args} failed: {stderr}")]
    Git { args: String, stderr: String },
    #[error("terminal: {0}")]
    Pty(String),
    #[error("terminal screen: {0}")]
    Screen(#[from] libghostty_vt::error::Error),
}

pub struct Workit {
    limit: usize,
    store: Store,
    disk: Disk,
    sandboxes: Sandboxes,
    programs: Programs,
}

impl Workit {
    /// Starts the server. Sandboxes end with the server that ran them, so
    /// whatever the last one left open is recorded as gone, and the
    /// sessions that were running resume.
    pub fn start(home: PathBuf, limit: usize, programs: Programs) -> Result<Workit, Error> {
        std::fs::create_dir_all(&home)?;
        let disk = Disk::new(home)?;
        let store = Store::open(disk.database().as_ref())?;
        let mut workit = Workit { limit, store, disk, sandboxes: Sandboxes::default(), programs };
        workit.request(|server| Ok(server.host_dies()))?;
        let pending: Vec<SessionId> = workit.load()?.db().to_restore.iter().cloned().collect();
        for session in pending {
            workit.request(|server| server.restore(&session, SandboxId::new()))?;
        }
        Ok(workit)
    }

    pub fn load(&self) -> Result<Server, Error> {
        self.store.load(self.limit)
    }

    /// Removes what the disk holds for Works that are not Active, and
    /// returns the folders it could not remove; run it before making new
    /// folders, so stale ones do not pile up.
    pub fn collect_garbage(&self) -> Result<Vec<(String, Error)>, Error> {
        Ok(self.disk.collect_garbage(&self.load()?))
    }

    /// Handles one request. What it creates on disk, and the sandboxes it
    /// opens, are made before the request commits, so a failure leaves the
    /// database as it was and ends the programs it started.
    pub fn request(
        &mut self,
        handle: impl FnOnce(&mut Server) -> Result<Vec<Change>, Refused>,
    ) -> Result<Vec<Change>, Error> {
        let pending = self.store.request(self.limit, handle)?;
        let mut started = Vec::new();
        for change in &pending.changes {
            self.disk.create(&pending.server, change)?;
            if let Change::OpenSandbox(sandbox, id) = change {
                let mounts = self.disk.mounts(&pending.server, *id)?;
                let program = self.programs.for_sandbox(&pending.changes, sandbox);
                started.push(self.sandboxes.start(sandbox, &mounts, &program)?);
            }
        }
        let changes = pending.commit()?;
        let mut started = started.into_iter();
        for change in &changes {
            match change {
                Change::OpenSandbox(..) => self.sandboxes.keep(started.next().expect("one start per opened sandbox")),
                Change::CloseSandbox(sandbox) => self.sandboxes.end(sandbox),
                _ => {}
            }
        }
        Ok(changes)
    }

    pub fn terminal(&self, sandbox: &SandboxId) -> Option<&Terminal> {
        self.sandboxes.terminal(sandbox)
    }

    /// Waits up to `timeout` for a sandbox's program to end, and closes the
    /// sandbox if the server has not already.
    pub fn close_exited(&mut self, timeout: Duration) -> Result<Option<SandboxId>, Error> {
        let Ok(exit) = self.sandboxes.exited().recv_timeout(timeout) else { return Ok(None) };
        if self.sandboxes.is_current(&exit) {
            self.request(|server| server.close_sandbox(&exit.sandbox))?;
        }
        Ok(Some(exit.sandbox))
    }
}
