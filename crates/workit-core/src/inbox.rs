//! What a person is to check on each Work: that its agent said something,
//! what changed on its threads, that the forge finished it. News gathers on
//! a Work until a person checks it or dismisses it. The Inbox knows nothing
//! of agents or forges: where they meet decides what brings news in.

use std::collections::BTreeMap;

use jiff::Timestamp;

use crate::watch::Change;
use crate::{Url, WorkId};

pub type Inbox = BTreeMap<WorkId, Notice>;

/// The news on a Work no person has checked yet.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Notice {
    /// When the latest news came.
    pub at: Timestamp,
    /// Its agent ended a turn, so it has something to say.
    pub said: bool,
    /// The forge finished the Work.
    pub finished: bool,
    pub updates: Vec<(Url, Change)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum News {
    Said,
    Changed(Vec<(Url, Change)>),
    Finished(Vec<(Url, Change)>),
}

/// The Work has news for a person, beside what they have not checked yet.
pub fn notify(inbox: &mut Inbox, work: WorkId, news: News, now: Timestamp) {
    let notice = inbox.entry(work).or_default();
    notice.at = now;
    match news {
        News::Said => notice.said = true,
        News::Changed(updates) => notice.updates.extend(updates),
        News::Finished(updates) => {
            notice.finished = true;
            notice.updates.extend(updates);
        }
    }
}

/// A person checked the Work, or set it aside: whether it held news.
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
        notify(&mut inbox, "a".into(), News::Said, at(1));
        notify(&mut inbox, "a".into(), News::Changed(vec![failed()]), at(2));
        notify(&mut inbox, "a".into(), News::Finished(vec![merged()]), at(3));
        assert_eq!(inbox[&WorkId::from("a")], Notice { at: at(3), said: true, finished: true, updates: vec![failed(), merged()] }, "a finish keeps what came before it");

        assert!(dismiss(&mut inbox, &"a".into()));
        assert!(!dismiss(&mut inbox, &"a".into()));
        notify(&mut inbox, "a".into(), News::Said, at(4));
        assert_eq!(inbox[&WorkId::from("a")], Notice { at: at(4), said: true, ..Notice::default() }, "news after a dismissal comes in alone");
    }
}
