//! The folders of Works' workspaces under the home's `workspaces/`: each a
//! worktree of its project's clone, on the Work's branch. A folder the state
//! stops naming waits a while to be deleted, so a Work opened again soon
//! takes it back as it was. It is deleted on a thread of its own, one folder
//! at a time, so the event loop thread never waits on a large folder.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use workit_core::{WorkId, refused};

use crate::Error;
use crate::disk::git;
use crate::event::{Ended, Event};

/// How long a dropped folder waits before it is deleted.
const KEPT: Duration = Duration::from_secs(10 * 60);

pub struct Workspaces {
    root: String,
    kept: Duration,
    queue: Queue,
    inbox: Sender<Event>,
}

/// The folders waiting to be deleted, and the one being deleted.
#[derive(Default)]
struct Queue {
    waiting: BTreeMap<WorkId, Waiting>,
    deleting: Option<WorkId>,
}

#[derive(Debug, Clone)]
struct Waiting {
    due: Instant,
    /// The clone the folder is a worktree of, if this server dropped it
    /// whole; a folder left from before a restart may be half deleted.
    clone: Option<String>,
}

#[derive(Debug, PartialEq)]
enum Claim {
    TakeBack,
    Busy,
    Make,
}

#[derive(Debug, PartialEq)]
enum Next {
    Delete(WorkId),
    /// Nothing to start until then; none while a folder is being deleted or
    /// none waits, since its end or a new one comes through the inbox.
    Wait(Option<Duration>),
}

impl Queue {
    /// What the Work's folder is to it now, opened from `clone`: its own to
    /// take back, being deleted, or to be made.
    fn claim(&mut self, id: &WorkId, clone: &str) -> Claim {
        if self.deleting.as_ref() == Some(id) {
            return Claim::Busy;
        }
        match self.waiting.remove(id) {
            Some(Waiting { clone: Some(from), .. }) if from == clone => Claim::TakeBack,
            _ => Claim::Make,
        }
    }

    /// Takes the folder due first by `now` to delete, unless one is being
    /// deleted, or says how long until one is due.
    fn next(&mut self, now: Instant) -> Next {
        if self.deleting.is_some() {
            return Next::Wait(None);
        }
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
    /// The folders of Works that are not `active` are left from before, and
    /// are due to be deleted at once. Each deletion says in the inbox when it
    /// ends.
    pub fn new(root: String, active: &BTreeSet<WorkId>, inbox: Sender<Event>) -> Result<Workspaces, Error> {
        Workspaces::keeping(root, active, inbox, KEPT)
    }

    fn keeping(root: String, active: &BTreeSet<WorkId>, inbox: Sender<Event>, kept: Duration) -> Result<Workspaces, Error> {
        std::fs::create_dir_all(&root)?;
        let now = Instant::now();
        let names = std::fs::read_dir(&root)?.flatten().map(|entry| entry.file_name().to_string_lossy().into_owned());
        let left = names.map(|name| WorkId::from(name.as_str())).filter(|id| !active.contains(id));
        let waiting = left.map(|id| (id, Waiting { due: now, clone: None })).collect();
        Ok(Workspaces { root, kept, queue: Queue { waiting, deleting: None }, inbox })
    }

    pub fn folder(&self, id: &WorkId) -> String {
        format!("{}/{id}", self.root)
    }

    /// Whether the Work's folder holds changes git has not committed.
    pub fn is_dirty(&self, id: &WorkId) -> Result<bool, Error> {
        Ok(!git(&self.folder(id), &["status", "--porcelain"])?.is_empty())
    }

    /// Gives the Work its folder: the one it dropped from `clone`, if that
    /// still waits, as it was; otherwise a new worktree of `clone`, from
    /// where its branch left off, or from the remote's default branch for a
    /// new Work.
    pub fn make(&mut self, clone: &str, id: &WorkId) -> Result<(), Error> {
        match self.queue.claim(id, clone) {
            Claim::TakeBack => Ok(()),
            Claim::Busy => Err(refused!("{id}'s old workspace is being deleted; try again in a moment").into()),
            Claim::Make => self.add_worktree(clone, id),
        }
    }

    /// The state no longer names the Work's folder, a worktree of `clone`:
    /// it waits to be deleted.
    pub fn discard(&mut self, clone: String, id: WorkId) {
        self.queue.waiting.insert(id, Waiting { due: Instant::now() + self.kept, clone: Some(clone) });
    }

    /// Starts deleting the folder due first, if one is, and says how long
    /// until another may start.
    pub fn collect(&mut self, now: Instant) -> Option<Duration> {
        match self.queue.next(now) {
            Next::Delete(id) => {
                let (folder, inbox) = (self.folder(&id), self.inbox.clone());
                thread::spawn(move || {
                    if let Err(error) = std::fs::remove_dir_all(&folder) {
                        crate::log!("could not remove {folder}: {error}");
                    }
                    let _ = inbox.send(Event::Ended(Ended::Deleted(id)));
                });
                None
            }
            Next::Wait(wait) => wait,
        }
    }

    /// The folder being deleted is gone, or could not be removed.
    pub fn deleted(&mut self, id: &WorkId) {
        if self.queue.deleting.as_ref() == Some(id) {
            self.queue.deleting = None;
        }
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
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use super::*;

    fn id(name: &str) -> WorkId {
        name.into()
    }

    #[test]
    fn a_folder_is_taken_back_only_whole_from_the_same_clone_and_not_while_deleted() {
        let now = Instant::now();
        let mut queue = Queue::default();
        queue.waiting.insert(id("whole"), Waiting { due: now, clone: Some("a".into()) });
        queue.waiting.insert(id("moved"), Waiting { due: now, clone: Some("a".into()) });
        queue.waiting.insert(id("left"), Waiting { due: now, clone: None });
        queue.deleting = Some(id("gone"));

        assert_eq!(queue.claim(&id("whole"), "a"), Claim::TakeBack);
        assert_eq!(queue.claim(&id("moved"), "b"), Claim::Make);
        assert_eq!(queue.claim(&id("left"), "a"), Claim::Make);
        assert_eq!(queue.claim(&id("gone"), "a"), Claim::Busy);
        assert_eq!(queue.claim(&id("new"), "a"), Claim::Make);
        assert!(queue.waiting.is_empty(), "a claimed folder no longer waits");
    }

    #[test]
    fn folders_are_deleted_one_at_a_time_the_first_due_first() {
        let now = Instant::now();
        let mut queue = Queue::default();
        queue.waiting.insert(id("later"), Waiting { due: now + Duration::from_secs(60), clone: None });
        queue.waiting.insert(id("due"), Waiting { due: now, clone: None });

        assert_eq!(queue.next(now), Next::Delete(id("due")));
        assert_eq!(queue.next(now), Next::Wait(None), "one folder at a time");
        queue.deleting = None;
        assert_eq!(queue.next(now), Next::Wait(Some(Duration::from_secs(60))));
    }

    /// Workspaces in `root`, and the inbox their deletions report to.
    fn workspaces(root: &Path, active: &[&str], kept: Duration) -> (Workspaces, mpsc::Receiver<Event>) {
        let (inbox, events) = mpsc::channel();
        let active = active.iter().map(|name| id(name)).collect();
        (Workspaces::keeping(root.to_str().unwrap().into(), &active, inbox, kept).unwrap(), events)
    }

    /// Starts the next deletion and waits for it to end, as the event loop
    /// thread would.
    fn delete_next(workspaces: &mut Workspaces, events: &mpsc::Receiver<Event>) -> WorkId {
        assert_eq!(workspaces.collect(Instant::now()), None, "a deletion starts");
        let Ok(Event::Ended(Ended::Deleted(deleted))) = events.recv_timeout(Duration::from_secs(10)) else { panic!("the deletion ends") };
        workspaces.deleted(&deleted);
        deleted
    }

    #[test]
    fn folders_left_from_before_are_deleted_and_active_ones_kept() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("workspaces");
        for name in ["left", "active"] {
            std::fs::create_dir_all(root.join(name).join("deep")).unwrap();
        }
        let (mut workspaces, events) = workspaces(&root, &["active"], KEPT);

        assert_eq!(delete_next(&mut workspaces, &events), id("left"));
        assert!(!root.join("left").exists());
        assert!(root.join("active").exists());
        assert_eq!(workspaces.collect(Instant::now()), None, "nothing else waits");
    }

    #[test]
    fn a_dropped_folder_waits_and_is_taken_back_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("workspaces");
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(root.join("a/notes"), "draft").unwrap();
        let (mut workspaces, _events) = workspaces(&root, &["a"], KEPT);

        workspaces.discard("clone".into(), id("a"));
        assert!(workspaces.collect(Instant::now()).is_some_and(|wait| wait > Duration::ZERO), "it waits");
        workspaces.make("clone", &id("a")).unwrap();
        assert_eq!(std::fs::read_to_string(root.join("a/notes")).unwrap(), "draft");
    }

    #[test]
    fn a_dropped_folder_is_deleted_once_due() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("workspaces");
        std::fs::create_dir_all(root.join("a")).unwrap();
        let (mut workspaces, events) = workspaces(&root, &["a"], Duration::ZERO);

        workspaces.discard("clone".into(), id("a"));
        assert_eq!(delete_next(&mut workspaces, &events), id("a"));
        assert!(!root.join("a").exists());
    }

    /// A clone of a new repository holding one commit, at `root/name`.
    fn clone_of_new_repository(root: &Path, name: &str) -> String {
        let (origin, clone) = (root.join(format!("{name}.origin")), root.join(name));
        let (origin, clone) = (origin.to_str().unwrap(), clone.to_str().unwrap());
        git(origin, &["init", "--quiet"]).unwrap();
        git(origin, &["-c", "user.name=t", "-c", "user.email=t@t", "commit", "--quiet", "--allow-empty", "-m", name]).unwrap();
        git(root.to_str().unwrap(), &["clone", "--quiet", origin, clone]).unwrap();
        clone.into()
    }

    #[test]
    fn a_folder_dropped_from_one_project_is_made_again_from_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let (before, after) = (clone_of_new_repository(dir.path(), "before"), clone_of_new_repository(dir.path(), "after"));
        let root = dir.path().join("workspaces");
        let (mut workspaces, _events) = workspaces(&root, &[], KEPT);
        workspaces.make(&before, &id("a")).unwrap();

        workspaces.discard(before, id("a"));
        workspaces.make(&after, &id("a")).unwrap();
        let folder = workspaces.folder(&id("a"));
        assert_eq!(git(&folder, &["log", "--format=%s"]).unwrap(), "after\n");
    }
}
