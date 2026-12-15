//! The folders of Works' workspaces under the home's `workspaces/`: each a
//! worktree of its project's clone, on the Work's branch. A folder the state
//! stops naming waits a while before a worker thread deletes it, so a Work
//! opened again soon takes it back as it was, and no request waits on
//! deleting a large folder.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use workit_core::{WorkId, refused};

use crate::Error;
use crate::disk::git;

/// How long a dropped folder waits before it is deleted.
const KEPT: Duration = Duration::from_secs(10 * 60);

pub struct Workspaces {
    root: String,
    kept: Duration,
    shared: Arc<Shared>,
}

struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
}

/// The folders waiting to be deleted, and the one being deleted.
#[derive(Default)]
struct Queue {
    waiting: BTreeMap<WorkId, Waiting>,
    deleting: Option<WorkId>,
    stopped: bool,
}

#[derive(Debug, Clone, Copy)]
struct Waiting {
    due: Instant,
    /// Dropped whole by this server, so its Work may take it back. A folder
    /// left from before a restart may be half deleted.
    whole: bool,
}

#[derive(Debug, PartialEq)]
enum Claim {
    TakeBack,
    Busy,
    Make,
}

enum Next {
    Delete(WorkId),
    Wait(Option<Duration>),
}

impl Queue {
    /// What the Work's folder is to it now: its own to take back, being
    /// deleted, or to be made.
    fn claim(&mut self, id: &WorkId) -> Claim {
        if self.deleting.as_ref() == Some(id) {
            return Claim::Busy;
        }
        match self.waiting.remove(id) {
            Some(Waiting { whole: true, .. }) => Claim::TakeBack,
            _ => Claim::Make,
        }
    }

    /// Takes the folder due first by `now` to delete, or says how long until
    /// one is due.
    fn next(&mut self, now: Instant) -> Next {
        let Some((id, waiting)) = self.waiting.iter().min_by_key(|(_, waiting)| waiting.due) else { return Next::Wait(None) };
        if waiting.due > now {
            return Next::Wait(Some(waiting.due - now));
        }
        let id = id.clone();
        self.waiting.remove(&id);
        self.deleting = Some(id.clone());
        Next::Delete(id)
    }
}

impl Workspaces {
    /// Starts the worker. The folders of Works that are not `active` are left
    /// from before, and are deleted first.
    pub fn new(root: String, active: &BTreeSet<WorkId>) -> Result<Workspaces, Error> {
        Workspaces::keeping(root, active, KEPT)
    }

    fn keeping(root: String, active: &BTreeSet<WorkId>, kept: Duration) -> Result<Workspaces, Error> {
        std::fs::create_dir_all(&root)?;
        let now = Instant::now();
        let names = std::fs::read_dir(&root)?.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned());
        let left = names.map(|name| WorkId::from(name.as_str())).filter(|id| !active.contains(id));
        let waiting = left.map(|id| (id, Waiting { due: now, whole: false })).collect();
        let shared = Arc::new(Shared { queue: Mutex::new(Queue { waiting, ..Queue::default() }), changed: Condvar::new() });
        let worker = (root.clone(), Arc::clone(&shared));
        thread::spawn(move || collect(&worker.0, &worker.1));
        Ok(Workspaces { root, kept, shared })
    }

    pub fn folder(&self, id: &WorkId) -> String {
        format!("{}/{id}", self.root)
    }

    /// Whether the Work's folder holds changes git has not committed.
    pub fn is_dirty(&self, id: &WorkId) -> Result<bool, Error> {
        Ok(!git(&self.folder(id), &["status", "--porcelain"])?.is_empty())
    }

    /// Gives the Work its folder: the one it dropped, if that still waits,
    /// as it was; otherwise a worktree of `clone`, from where its branch
    /// left off, or from the remote's default branch for a new Work.
    pub fn make(&self, clone: &str, id: &WorkId) -> Result<(), Error> {
        let claim = self.queue().claim(id);
        match claim {
            Claim::TakeBack => Ok(()),
            Claim::Busy => Err(refused!("{id}'s old workspace is being deleted; try again in a moment").into()),
            Claim::Make => self.add_worktree(clone, id),
        }
    }

    /// The state no longer names the Work's folder: it waits to be deleted.
    pub fn discard(&self, id: WorkId) {
        self.queue().waiting.insert(id, Waiting { due: Instant::now() + self.kept, whole: true });
        self.shared.changed.notify_all();
    }

    fn add_worktree(&self, clone: &str, id: &WorkId) -> Result<(), Error> {
        let (folder, branch) = (self.folder(id), format!("workit/{id}"));
        if Path::new(&folder).exists() {
            std::fs::remove_dir_all(&folder)?;
        }
        git(clone, &["worktree", "prune"])?;
        git(clone, &["fetch", "--quiet", "origin"])?;
        if git(clone, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok() {
            git(clone, &["worktree", "add", "--quiet", &folder, &branch])?;
        } else {
            git(clone, &["worktree", "add", "--quiet", "-b", &branch, &folder, "origin/HEAD"])?;
        }
        Ok(())
    }

    fn queue(&self) -> MutexGuard<'_, Queue> {
        lock(&self.shared)
    }
}

impl Drop for Workspaces {
    fn drop(&mut self) {
        self.queue().stopped = true;
        self.shared.changed.notify_all();
    }
}

/// The worker: deletes each folder once it is due, until the workspaces
/// are dropped.
fn collect(root: &str, shared: &Shared) {
    let mut queue = lock(shared);
    while !queue.stopped {
        queue = match queue.next(Instant::now()) {
            Next::Delete(id) => {
                drop(queue);
                let folder = format!("{root}/{id}");
                if let Err(error) = std::fs::remove_dir_all(&folder) {
                    eprintln!("workit server: could not remove {folder}: {error}");
                }
                let mut queue = lock(shared);
                queue.deleting = None;
                queue
            }
            Next::Wait(None) => shared.changed.wait(queue).expect("no one panics holding the queue"),
            Next::Wait(Some(wait)) => shared.changed.wait_timeout(queue, wait).expect("no one panics holding the queue").0,
        };
    }
}

fn lock(shared: &Shared) -> MutexGuard<'_, Queue> {
    shared.queue.lock().expect("no one panics holding the queue")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(name: &str) -> WorkId {
        name.into()
    }

    #[test]
    fn a_folder_is_taken_back_only_whole_and_not_while_deleted() {
        let now = Instant::now();
        let mut queue = Queue::default();
        queue.waiting.insert(id("whole"), Waiting { due: now, whole: true });
        queue.waiting.insert(id("left"), Waiting { due: now, whole: false });
        queue.deleting = Some(id("gone"));

        assert_eq!(queue.claim(&id("whole")), Claim::TakeBack);
        assert_eq!(queue.claim(&id("left")), Claim::Make);
        assert_eq!(queue.claim(&id("gone")), Claim::Busy);
        assert_eq!(queue.claim(&id("new")), Claim::Make);
        assert!(queue.waiting.is_empty(), "a claimed folder no longer waits");
    }

    #[test]
    fn the_folder_due_first_is_deleted_first() {
        let now = Instant::now();
        let mut queue = Queue::default();
        queue.waiting.insert(id("later"), Waiting { due: now + Duration::from_secs(60), whole: true });
        queue.waiting.insert(id("due"), Waiting { due: now, whole: true });

        assert!(matches!(queue.next(now), Next::Delete(deleted) if deleted == id("due")));
        assert_eq!(queue.deleting, Some(id("due")));
        assert!(matches!(queue.next(now), Next::Wait(Some(wait)) if wait == Duration::from_secs(60)));
    }

    fn eventually(what: &str, done: impl Fn() -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn folders_left_from_before_are_deleted_and_active_ones_kept() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("workspaces");
        for name in ["left", "active"] {
            std::fs::create_dir_all(root.join(name).join("deep")).unwrap();
        }
        let active = BTreeSet::from([id("active")]);
        let _workspaces = Workspaces::keeping(root.to_str().unwrap().into(), &active, KEPT).unwrap();

        eventually("the left folder is deleted", || !root.join("left").exists());
        assert!(root.join("active").exists());
    }

    #[test]
    fn a_dropped_folder_waits_and_is_taken_back_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("workspaces");
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(root.join("a/notes"), "draft").unwrap();
        let workspaces = Workspaces::keeping(root.to_str().unwrap().into(), &BTreeSet::from([id("a")]), KEPT).unwrap();

        workspaces.discard(id("a"));
        workspaces.make("no clone is needed to take it back", &id("a")).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a/notes")).unwrap(), "draft");
    }

    #[test]
    fn a_dropped_folder_is_deleted_once_due() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("workspaces");
        std::fs::create_dir_all(root.join("a")).unwrap();
        let workspaces = Workspaces::keeping(root.to_str().unwrap().into(), &BTreeSet::from([id("a")]), Duration::ZERO).unwrap();

        workspaces.discard(id("a"));
        eventually("the dropped folder is deleted", || !root.join("a").exists());
    }
}
