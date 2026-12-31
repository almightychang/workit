use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use workit_core::watch::{self, Snapshot};
use workit_core::{Refused, State, Url, WorkId, refused};
use workit_forge::{Forge, Left, Memo, Repository, Thread};

use crate::Error;
use crate::event::{Ended, Event};

const EVERY: Duration = Duration::from_secs(60);

const RESERVE: u64 = 1000;

pub fn thread(url: &str) -> Result<Url, Refused> {
    let on_forge: Thread = url.parse().map_err(|error| refused!("{error}"))?;
    Ok(on_forge.to_string().as_str().into())
}

pub struct Watcher {
    forge: Arc<Forge>,
    inbox: Sender<Event>,
    memos: BTreeMap<Url, Memo>,
    schedule: Schedule,
}

#[derive(Default)]
pub struct Seen {
    pub snapshots: Vec<(Url, Snapshot)>,
    pub found: Vec<(WorkId, Url)>,
    pub failed: Vec<String>,
}

pub struct Looked {
    seen: Seen,
    memos: Vec<(Url, Memo)>,
    wait: Duration,
}

struct Schedule {
    due: Instant,
    looking: bool,
    again: bool,
}

#[derive(Debug, PartialEq)]
enum Next {
    Look,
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
    pub fn new(inbox: Sender<Event>) -> Watcher {
        let schedule = Schedule { due: Instant::now(), looking: false, again: false };
        Watcher { forge: Arc::new(Forge::new()), inbox, memos: BTreeMap::new(), schedule }
    }

    pub fn look(&mut self, now: Instant, state: impl FnOnce() -> Result<State, Error>) -> Option<Duration> {
        match self.schedule.next(now) {
            Next::Wait(wait) => return wait,
            Next::Look => {}
        }
        let round = match state() {
            Ok(state) => self.round(&state),
            Err(error) => {
                crate::log!("reading what to watch: {error}");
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

    pub fn looked(&mut self, looked: Looked) -> Seen {
        self.memos.extend(looked.memos);
        self.schedule.looked(Instant::now(), looked.wait);
        looked.seen
    }

    pub fn soon(&mut self) {
        self.schedule.soon(Instant::now());
    }

    fn round(&mut self, state: &State) -> Round {
        let threads = watch::threads(state);
        self.memos.retain(|thread, _| threads.contains(thread));
        let threads = threads.into_iter().filter_map(|thread| Some((thread.to_string().parse().ok()?, self.memos.get(&thread).cloned(), thread)));
        let branches = watch::branches(state).into_iter().filter_map(|(work, (url, branch))| Some((work, url.to_string().parse().ok()?, branch)));
        Round { threads: threads.collect(), branches: branches.collect() }
    }
}

#[derive(Default)]
struct Round {
    threads: Vec<(Thread, Option<Memo>, Url)>,
    branches: Vec<(WorkId, Repository, String)>,
}

impl Round {
    fn is_empty(&self) -> bool {
        self.threads.is_empty() && self.branches.is_empty()
    }

    fn run(self, forge: &Forge) -> Looked {
        let threads = self.threads.into_iter().map(|(on_forge, last, thread)| ((thread, last.as_ref().map(Memo::snapshot).cloned()), on_forge, last));
        let found = forge.look(threads.collect(), self.branches);
        let mut seen = Seen { failed: found.failed.iter().map(ToString::to_string).collect(), ..Seen::default() };
        for (work, pulls) in found.branches {
            seen.found.extend(pulls.iter().map(|pull| (work.clone(), pull.to_string().as_str().into())));
        }
        let mut memos = Vec::new();
        for ((thread, last), memo) in found.threads {
            if last.as_ref() != Some(memo.snapshot()) {
                seen.snapshots.push((thread.clone(), memo.snapshot().clone()));
            }
            memos.push((thread, memo));
        }
        Looked { seen, memos, wait: wait(&found.failed, &found.left, Timestamp::now()) }
    }
}

fn wait(failed: &[workit_forge::Error], left: &[Left], now: Timestamp) -> Duration {
    let asked = failed.iter().filter_map(|error| match error {
        workit_forge::Error::Limited { retry_after, .. } => Some(retry_after.unwrap_or(EVERY)),
        _ => None,
    });
    let low = left.iter().filter(|left| left.remaining < RESERVE).map(|left| Duration::try_from(left.reset.duration_since(now)).unwrap_or_default());
    asked.chain(low).fold(EVERY, Duration::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_run_one_at_a_time_every_minute() {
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
    fn a_look_waits_for_a_low_limit_to_reset() {
        let now: Timestamp = "2026-12-17T00:00:00Z".parse().unwrap();
        let reset = now + jiff::SignedDuration::from_mins(20);
        let left = |remaining| Left { remaining, reset };
        assert_eq!(wait(&[], &[], now), EVERY);
        assert_eq!(wait(&[], &[left(RESERVE)], now), EVERY, "the reserve is still whole");
        assert_eq!(wait(&[], &[left(RESERVE - 1)], now), Duration::from_secs(20 * 60));
        assert_eq!(wait(&[], &[Left { remaining: 0, reset: now - jiff::SignedDuration::from_mins(1) }], now), EVERY, "already reset");
    }

    #[test]
    fn a_look_waits_as_long_as_a_forge_asks() {
        let now = Timestamp::now();
        let limited = |retry_after| workit_forge::Error::Limited { url: String::new(), retry_after };
        assert_eq!(wait(&[limited(Some(Duration::from_secs(600)))], &[], now), Duration::from_secs(600));
        assert_eq!(wait(&[limited(Some(Duration::from_secs(1)))], &[], now), EVERY, "never sooner than a minute");
        assert_eq!(wait(&[limited(None)], &[], now), EVERY);
    }

    #[test]
    fn a_thread_reads_back_as_its_one_spelling() {
        assert_eq!(thread("https://gitlab.com/group/name/-/work_items/3").unwrap(), Url::from("https://gitlab.com/group/name/-/issues/3"));
        assert!(thread("https://example.com/somewhere").is_err());
    }
}
