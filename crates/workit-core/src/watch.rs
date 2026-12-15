//! The issues and pull requests on a forge, GitHub or GitLab, that Works
//! watch: which Work watches which page, what workit last saw of each, and
//! what changed between two looks. A GitLab merge request is a pull request
//! here.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::str::FromStr;

use jiff::Timestamp;

use crate::{Refused, State as Workit, Url, WorkId, refused};

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub title: String,
    pub state: State,
    pub updated: Timestamp,
    /// What people wrote on it, review comments included.
    pub comments: u32,
    /// A pull request's CI on its latest commit; none for an issue, or
    /// before any check reports.
    pub checks: Option<Checks>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Open,
    Closed,
    /// Only a pull request merges.
    Merged,
}

impl State {
    pub const ALL: [State; 3] = [State::Open, State::Closed, State::Merged];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checks {
    Pending,
    Passed,
    /// Any check failed, even while others still run.
    Failed,
}

impl Checks {
    pub const ALL: [Checks; 3] = [Checks::Pending, Checks::Passed, Checks::Failed];
}

/// What changed on a page between two looks.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    State { from: State, to: State },
    Comments { added: u32 },
    Checks { from: Option<Checks>, to: Option<Checks> },
}

/// The Work watches the page from now on.
pub fn link(state: &mut Workit, work: WorkId, page: Url) -> Result<(), Refused> {
    state.work(&work)?;
    state.links.insert((work, page));
    Ok(())
}

/// The Work stops watching the page; a page no Work watches is forgotten.
pub fn unlink(state: &mut Workit, work: WorkId, page: Url) -> Result<(), Refused> {
    if !state.links.remove(&(work.clone(), page.clone())) {
        return Err(refused!("{work} does not watch {page}"));
    }
    if !state.links.iter().any(|(_, linked)| *linked == page) {
        state.snapshots.remove(&page);
    }
    Ok(())
}

/// Keeps what the page is now, and says what changed since the last look.
/// The first look only sets what later ones are told apart from; a page no
/// Work watches any more is ignored.
pub fn observe(state: &mut Workit, page: Url, now: Snapshot) -> Vec<Change> {
    if !state.links.iter().any(|(_, linked)| *linked == page) {
        return Vec::new();
    }
    let changes = state.snapshots.get(&page).map(|before| changes(before, &now)).unwrap_or_default();
    state.snapshots.insert(page, now);
    changes
}

fn changes(before: &Snapshot, now: &Snapshot) -> Vec<Change> {
    let state = (before.state != now.state).then_some(Change::State { from: before.state, to: now.state });
    let comments = (now.comments > before.comments).then(|| Change::Comments { added: now.comments - before.comments });
    let checks = (before.checks != now.checks).then_some(Change::Checks { from: before.checks, to: now.checks });
    [state, comments, checks].into_iter().flatten().collect()
}

/// The pages to look at: those watched by an unfinished Work.
pub fn pages(state: &Workit) -> BTreeSet<Url> {
    state.links.iter().filter(|(work, _)| !state.is_finished(work)).map(|(_, page)| page.clone()).collect()
}

/// Where to look for pull requests made from an unfinished Work's branch:
/// its project's address.
pub fn branches(state: &Workit) -> BTreeMap<WorkId, Url> {
    let unfinished = state.works.iter().filter(|(_, work)| !work.status.is_finished());
    unfinished.filter_map(|(id, work)| Some((id.clone(), state.projects.get(work.project.as_ref()?)?.url.clone()))).collect()
}

macro_rules! words {
    ($type:ident { $($variant:ident = $word:literal),* }) => {
        impl fmt::Display for $type {
            fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str(match self { $($type::$variant => $word),* })
            }
        }

        impl FromStr for $type {
            type Err = Refused;

            fn from_str(word: &str) -> Result<$type, Refused> {
                match word {
                    $($word => Ok($type::$variant),)*
                    _ => Err(refused!("{word:?} is not a {}", stringify!($type))),
                }
            }
        }
    };
}

words!(State { Open = "open", Closed = "closed", Merged = "merged" });
words!(Checks { Pending = "pending", Passed = "passed", Failed = "failed" });

/// The checks as a word, `-` for none.
fn word(checks: Option<Checks>) -> String {
    checks.map_or("-".into(), |checks| checks.to_string())
}

impl fmt::Display for Change {
    /// One line, read back by `FromStr`: `state open merged`, `comments 3`,
    /// `checks pending failed`.
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Change::State { from, to } => write!(f, "state {from} {to}"),
            Change::Comments { added } => write!(f, "comments {added}"),
            Change::Checks { from, to } => write!(f, "checks {} {}", word(*from), word(*to)),
        }
    }
}

impl FromStr for Change {
    type Err = Refused;

    fn from_str(line: &str) -> Result<Change, Refused> {
        let unreadable = || refused!("{line:?} is not a change");
        let checks = |word: &str| if word == "-" { Ok(None) } else { word.parse().map(Some) };
        match line.split(' ').collect::<Vec<_>>()[..] {
            ["state", from, to] => Ok(Change::State { from: from.parse()?, to: to.parse()? }),
            ["comments", added] => Ok(Change::Comments { added: added.parse().map_err(|_| unreadable())? }),
            ["checks", from, to] => Ok(Change::Checks { from: checks(from)?, to: checks(to)? }),
            _ => Err(unreadable()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Project, ProjectId, Status, Work};

    const PAGE: &str = "https://github.com/owner/name/pull/1";

    fn snapshot(state: State, comments: u32, checks: Option<Checks>) -> Snapshot {
        Snapshot { title: "fix".into(), state, updated: Timestamp::UNIX_EPOCH, comments, checks }
    }

    fn with_work(id: &str, status: Status) -> Workit {
        let mut state = Workit::default();
        state.works.insert(id.into(), Work { status, ..Work::default() });
        state
    }

    #[test]
    fn the_first_look_changes_nothing_and_later_ones_say_what_did() {
        let mut state = with_work("a", Status::InProgress);
        link(&mut state, "a".into(), PAGE.into()).unwrap();

        assert_eq!(observe(&mut state, PAGE.into(), snapshot(State::Open, 1, None)), []);
        let changes = observe(&mut state, PAGE.into(), snapshot(State::Merged, 3, Some(Checks::Passed)));
        assert_eq!(changes, [
            Change::State { from: State::Open, to: State::Merged },
            Change::Comments { added: 2 },
            Change::Checks { from: None, to: Some(Checks::Passed) },
        ]);
        assert_eq!(observe(&mut state, PAGE.into(), snapshot(State::Merged, 2, Some(Checks::Passed))), [], "a deleted comment is no news");
    }

    #[test]
    fn a_page_no_work_watches_is_forgotten_and_ignored() {
        let mut state = with_work("a", Status::InProgress);
        state.works.insert("b".into(), Work::default());
        link(&mut state, "a".into(), PAGE.into()).unwrap();
        link(&mut state, "b".into(), PAGE.into()).unwrap();
        observe(&mut state, PAGE.into(), snapshot(State::Open, 0, None));

        unlink(&mut state, "a".into(), PAGE.into()).unwrap();
        assert!(state.snapshots.contains_key(&Url::from(PAGE)), "b still watches it");
        unlink(&mut state, "b".into(), PAGE.into()).unwrap();
        assert!(state.snapshots.is_empty());
        assert_eq!(observe(&mut state, PAGE.into(), snapshot(State::Closed, 0, None)), []);
        assert!(state.snapshots.is_empty());
        assert!(unlink(&mut state, "b".into(), PAGE.into()).is_err());
        assert!(link(&mut state, "none".into(), PAGE.into()).is_err());
    }

    #[test]
    fn only_unfinished_works_are_looked_at() {
        let mut state = with_work("open", Status::InReview);
        state.works.insert("done".into(), Work { status: Status::Done, ..Work::default() });
        link(&mut state, "open".into(), PAGE.into()).unwrap();
        link(&mut state, "done".into(), "https://github.com/owner/name/issues/2".into()).unwrap();
        assert_eq!(pages(&state), BTreeSet::from([Url::from(PAGE)]));

        let project = ProjectId::from("p");
        state.projects.insert(project.clone(), Project { name: "p".parse().unwrap(), url: "git@github.com:owner/name.git".into() });
        for work in state.works.values_mut() {
            work.project = Some(project.clone());
        }
        assert_eq!(branches(&state), BTreeMap::from([(WorkId::from("open"), Url::from("git@github.com:owner/name.git"))]));
    }

    #[test]
    fn a_change_reads_back_as_itself() {
        for change in [
            Change::State { from: State::Open, to: State::Closed },
            Change::Comments { added: 4 },
            Change::Checks { from: None, to: Some(Checks::Failed) },
        ] {
            assert_eq!(change.to_string().parse::<Change>().unwrap(), change);
        }
    }
}
