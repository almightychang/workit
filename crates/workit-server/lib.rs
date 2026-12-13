//! The workit server: the domain decides, the store keeps what it decided,
//! and the disk holds the clones and worktrees it decided on.

pub mod disk;
pub mod domain;
pub mod store;

use std::path::PathBuf;

use disk::Disk;
use domain::{Change, Refused, Server};
use store::Store;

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
}

pub struct Workit {
    limit: usize,
    store: Store,
    disk: Disk,
}

impl Workit {
    pub fn open(home: PathBuf, limit: usize) -> Result<Workit, Error> {
        std::fs::create_dir_all(&home)?;
        let disk = Disk::new(home)?;
        Ok(Workit { limit, store: Store::open(disk.database().as_ref())?, disk })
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

    /// Handles one request. What it creates on disk is made before the
    /// request commits, so a failure leaves the database as it was.
    pub fn request(
        &mut self,
        handle: impl FnOnce(&mut Server) -> Result<Vec<Change>, Refused>,
    ) -> Result<Vec<Change>, Error> {
        let pending = self.store.request(self.limit, handle)?;
        for change in &pending.changes {
            self.disk.create(&pending.server, change)?;
        }
        pending.commit()
    }
}
