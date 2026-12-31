use std::collections::BTreeMap;

use jiff::Timestamp;

use crate::watch::Change;
use crate::{Url, WorkId};

pub type Inbox = BTreeMap<WorkId, Notice>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Notice {
    pub updated: Timestamp,
    pub finished: bool,
    pub updates: Vec<(Url, Change)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum News {
    Replied,
    ThreadsChanged(Vec<(Url, Change)>),
    WorkFinished(Vec<(Url, Change)>),
}

pub fn post(inbox: &mut Inbox, work: WorkId, news: News, now: Timestamp) {
    let notice = inbox.entry(work).or_default();
    notice.updated = now;
    match news {
        News::Replied => {}
        News::ThreadsChanged(updates) => notice.updates.extend(updates),
        News::WorkFinished(updates) => {
            notice.finished = true;
            notice.updates.extend(updates);
        }
    }
}

pub fn dismiss(inbox: &mut Inbox, work: &WorkId) -> bool {
    inbox.remove(work).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::{Checks, State as Thread};

    const THREAD: &str = "https://github.com/owner/name/pull/1";

    fn at(seconds: i64) -> Timestamp {
        Timestamp::from_second(seconds).unwrap()
    }

    fn failed() -> (Url, Change) {
        (THREAD.into(), Change::Checks { from: Some(Checks::Pending), to: Some(Checks::Failed) })
    }

    fn merged() -> (Url, Change) {
        (THREAD.into(), Change::State { from: Thread::Open, to: Thread::Merged })
    }

    #[test]
    fn news_gathers_on_a_work_until_a_person_dismisses_it() {
        let mut inbox = Inbox::new();
        post(&mut inbox, "a".into(), News::Replied, at(1));
        post(&mut inbox, "a".into(), News::ThreadsChanged(vec![failed()]), at(2));
        post(&mut inbox, "a".into(), News::WorkFinished(vec![merged()]), at(3));
        assert_eq!(inbox[&WorkId::from("a")], Notice { updated: at(3), finished: true, updates: vec![failed(), merged()] }, "a finish keeps what came before it");

        assert!(dismiss(&mut inbox, &"a".into()));
        assert!(!dismiss(&mut inbox, &"a".into()));
        post(&mut inbox, "a".into(), News::Replied, at(4));
        assert_eq!(inbox[&WorkId::from("a")], Notice { updated: at(4), ..Notice::default() }, "news after a dismissal comes in alone");
    }
}
