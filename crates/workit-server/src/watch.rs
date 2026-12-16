//! Looking at the forge threads Works watch, every few minutes, on a thread
//! of its own, so the event loop thread never waits on the web. A look also
//! finds the pull requests made from each unfinished Work's branch. What it
//! saw comes back through the inbox, and the core decides what changed.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use workit_core::watch::{self, Snapshot};
use workit_core::{Refused, State, Url, WorkId, refused};
use workit_forge::{Forge, Memo, Repository, Thread};

use crate::Error;
use crate::event::{Ended, Event};

/// How long after one look the next one starts.
const EVERY: Duration = Duration::from_secs(5 * 60);

/// The issue or pull request at `url`, spelled the one way every address
/// of it reads back as.
pub fn thread(url: &str) -> Result<Url, Refused> {
    let on_forge: Thread = url.parse().map_err(|error| refused!("{error}"))?;
    Ok(on_forge.to_string().as_str().into())
}

pub struct Watcher {
    forge: Arc<Forge>,
    inbox: Sender<Event>,
    /// What each thread was when last fetched, so an unchanged one costs
    /// little; forgotten with the server, when every thread is fetched anew.
    memos: BTreeMap<Url, Memo>,
    schedule: Schedule,
}

/// What a look saw: what the core is told.
#[derive(Default)]
pub struct Seen {
    pub snapshots: Vec<(Url, Snapshot)>,
    /// Pull requests made from a Work's branch.
    pub found: Vec<(WorkId, Url)>,
    pub failed: Vec<String>,
}

/// A look that ended: what it saw, and what is the watcher's own.
pub struct Looked {
    seen: Seen,
    memos: Vec<(Url, Memo)>,
    /// How long until the next look: longer when a forge asked to wait.
    wait: Duration,
}

/// When to look next. A look runs on its own, one at a time.
struct Schedule {
    due: Instant,
    looking: bool,
    /// A thread to look at came while a look ran, so the next is due at once.
    again: bool,
}

#[derive(Debug, PartialEq)]
enum Next {
    Look,
    /// Nothing to start until then; none while a look runs, since its end
    /// comes through the inbox.
    Wait(Option<Duration>),
}

impl Schedule {
    fn next(&mut self, now: Instant) -> Next {
        if self.looking {
            return Next::Wait(None);
        }
        if self.due > now {
            return Next::Wait(Some(self.due - now));
        }
        self.looking = true;
        Next::Look
    }

    fn looked(&mut self, now: Instant, wait: Duration) {
        self.looking = false;
        self.due = if std::mem::take(&mut self.again) { now } else { now + wait };
    }

    fn soon(&mut self, now: Instant) {
        if self.looking {
            self.again = true;
        } else {
            self.due = now;
        }
    }
}

impl Watcher {
    /// A watcher whose looks end in the inbox. The first look is due at once.
    pub fn new(inbox: Sender<Event>) -> Watcher {
        let schedule = Schedule { due: Instant::now(), looking: false, again: false };
        Watcher { forge: Arc::new(Forge::new()), inbox, memos: BTreeMap::new(), schedule }
    }

    /// Starts a look at what `state` says to watch, if one is due, and says
    /// how long until another may start.
    pub fn look(&mut self, now: Instant, state: impl FnOnce() -> Result<State, Error>) -> Option<Duration> {
        match self.schedule.next(now) {
            Next::Wait(wait) => return wait,
            Next::Look => {}
        }
        let round = match state() {
            Ok(state) => self.round(&state),
            Err(error) => {
                eprintln!("workit server: reading what to watch: {error}");
                Round::default()
            }
        };
        if round.is_empty() {
            self.schedule.looked(now, EVERY);
            return Some(EVERY);
        }
        let (forge, inbox) = (self.forge.clone(), self.inbox.clone());
        std::thread::spawn(move || {
            let _ = inbox.send(Event::Ended(Ended::Looked(round.run(&forge))));
        });
        None
    }

    /// Takes back what the look kept for the next one, and hands on what it
    /// saw.
    pub fn looked(&mut self, looked: Looked) -> Seen {
        self.memos.extend(looked.memos);
        self.schedule.looked(Instant::now(), looked.wait);
        looked.seen
    }

    /// A new thread to watch: the next look is due at once.
    pub fn soon(&mut self) {
        self.schedule.soon(Instant::now());
    }

    /// What a look at `state` asks of the forges. What was fetched of
    /// threads no longer watched is dropped; a project not on a forge has no pull
    /// requests.
    fn round(&mut self, state: &State) -> Round {
        let threads = watch::threads(state);
        self.memos.retain(|thread, _| threads.contains(thread));
        let threads = threads.into_iter().filter_map(|thread| Some((thread.to_string().parse().ok()?, self.memos.get(&thread).cloned(), thread)));
        let branches = watch::branches(state).into_iter().filter_map(|(work, url)| Some((work, url.to_string().parse().ok()?)));
        Round { threads: threads.collect(), branches: branches.collect() }
    }
}

#[derive(Default)]
struct Round {
    threads: Vec<(Thread, Option<Memo>, Url)>,
    branches: Vec<(WorkId, Repository)>,
}

impl Round {
    fn is_empty(&self) -> bool {
        self.threads.is_empty() && self.branches.is_empty()
    }

    /// Asks the forges, thread by thread. A forge that asks to wait ends the
    /// look; any other failure skips only what failed.
    fn run(self, forge: &Forge) -> Looked {
        let mut looked = Looked { seen: Seen::default(), memos: Vec::new(), wait: EVERY };
        for (work, repository) in self.branches {
            match forge.pull_requests(&repository, &format!("workit/{work}")) {
                Ok(threads) => looked.seen.found.extend(threads.iter().map(|thread| (work.clone(), thread.to_string().as_str().into()))),
                Err(error) if looked.failed(&error) => return looked,
                Err(_) => {}
            }
        }
        for (on_forge, last, thread) in self.threads {
            match forge.get(&on_forge, last.as_ref()) {
                Ok(memo) => {
                    if last.as_ref().map(Memo::snapshot) != Some(memo.snapshot()) {
                        looked.seen.snapshots.push((thread.clone(), memo.snapshot().clone()));
                    }
                    looked.memos.push((thread, memo));
                }
                Err(error) if looked.failed(&error) => return looked,
                Err(_) => {}
            }
        }
        looked
    }
}

impl Looked {
    /// Notes the failure, and whether the look must stop for it.
    fn failed(&mut self, error: &workit_forge::Error) -> bool {
        self.seen.failed.push(error.to_string());
        let workit_forge::Error::Limited { retry_after, .. } = error else { return false };
        self.wait = retry_after.map_or(EVERY, |wait| wait.max(EVERY));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_run_one_at_a_time_every_few_minutes() {
        let now = Instant::now();
        let mut schedule = Schedule { due: now, looking: false, again: false };

        assert_eq!(schedule.next(now), Next::Look);
        assert_eq!(schedule.next(now), Next::Wait(None), "one look at a time");
        schedule.looked(now, EVERY);
        assert_eq!(schedule.next(now), Next::Wait(Some(EVERY)));
    }

    #[test]
    fn a_new_thread_is_looked_at_soon_even_while_a_look_runs() {
        let now = Instant::now();
        let mut schedule = Schedule { due: now + EVERY, looking: false, again: false };
        schedule.soon(now);
        assert_eq!(schedule.next(now), Next::Look);

        schedule.soon(now);
        schedule.looked(now, EVERY);
        assert_eq!(schedule.next(now), Next::Look, "the look that ran may have missed it");
    }

    #[test]
    fn a_thread_reads_back_as_its_one_spelling() {
        assert_eq!(thread("https://gitlab.com/group/name/-/work_items/3").unwrap(), Url::from("https://gitlab.com/group/name/-/issues/3"));
        assert!(thread("https://example.com/somewhere").is_err());
    }
}
