//! The workit server, the shell around the core: the core decides each
//! request, the store keeps what it decided, the disk makes the clones and
//! worktrees, and the sandboxes run the programs it opened them for.

pub mod disk;
pub mod sandbox;
pub mod store;
pub mod terminal;

use std::path::PathBuf;
use std::time::Duration;

use disk::Disk;
use workit_core::{Decision, Effect, Refused, SandboxId, SessionId, State, Write, session};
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
    #[error("the database does not match the state at {0:?}")]
    Diverged(Write),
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
        workit.request(|state| Ok(session::host_dies(state)))?;
        let state = workit.load()?;
        let waiting = state.sessions.iter().filter(|(_, session)| session.awaiting_restore);
        for id in waiting.map(|(id, _)| id).cloned().collect::<Vec<SessionId>>() {
            workit.request(|state| session::restore(state, &id, SandboxId::new()))?;
        }
        Ok(workit)
    }

    pub fn load(&self) -> Result<State, Error> {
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
    /// database as it was and ends the programs it started; sandboxes it
    /// closes end once it has committed.
    pub fn request(&mut self, decide: impl FnOnce(&State) -> Result<Decision, Refused>) -> Result<(), Error> {
        let pending = self.store.request(self.limit, decide)?;
        let mut started = Vec::new();
        for effect in &pending.decision.effects {
            match effect {
                Effect::Clone { project, url } => self.disk.clone_project(*project, url)?,
                Effect::AddWorktree { project, work } => self.disk.add_worktree(*project, *work)?,
                Effect::Open { sandbox, work, project, program } => {
                    let mounts = self.disk.mounts(*project, *work)?;
                    started.push(self.sandboxes.start(sandbox, &mounts, &self.programs.command(program))?);
                }
                Effect::Close(_) => {}
            }
        }
        let decision = pending.commit()?;
        started.into_iter().for_each(|started| self.sandboxes.keep(started));
        for effect in &decision.effects {
            if let Effect::Close(sandbox) = effect {
                self.sandboxes.end(sandbox);
            }
        }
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
            self.request(|state| workit_core::sandbox::close(state, &exit.sandbox))?;
        }
        Ok(Some(exit.sandbox))
    }
}
