//! What a person searches Works for, and which Works that finds. It only
//! decides; the server reads the Works it is asked about.

use workit_protocol::Thread;

use crate::watch;

/// Words, all of which a Work must match.
pub struct Query(Vec<Term>);

#[derive(Debug, PartialEq)]
enum Term {
    /// An issue or pull request by its page, in its one spelling.
    Address(String),
    /// An issue or pull request as a forge refers to it: `#12`,
    /// `owner/name#12` or `group/name!12`.
    Reference(String),
    /// Any other text.
    Text(String),
}

/// What a search looks at in a Work.
pub struct Subject<'a> {
    pub id: &'a str,
    pub project: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub threads: &'a [Thread],
}

impl Query {
    pub fn new(text: &str) -> Query {
        Query(text.split_whitespace().map(Term::new).collect())
    }

    pub fn matches(&self, subject: &Subject) -> bool {
        let written = [subject.id, subject.project, subject.title, subject.body].map(str::to_lowercase);
        let references: Vec<String> = subject.threads.iter().map(|thread| thread.reference.to_lowercase()).collect();
        self.0.iter().all(|term| match term {
            Term::Address(address) => subject.threads.iter().any(|thread| thread.url.to_lowercase() == *address),
            Term::Reference(word) => references.iter().any(|reference| refers(word, reference)),
            Term::Text(word) => written.iter().chain(&references).any(|text| text.contains(word)),
        })
    }
}

impl Term {
    fn new(word: &str) -> Term {
        if let Ok(address) = watch::thread(word) {
            return Term::Address(address.to_string().to_lowercase());
        }
        let word = word.to_lowercase();
        let numbered = word.rsplit_once(['#', '!']).is_some_and(|(_, number)| number.parse::<u64>().is_ok());
        if numbered { Term::Reference(word) } else { Term::Text(word) }
    }
}

/// Whether `word` is the whole reference or ends it from its repository's
/// name or its mark on, so `#12` is not found in `owner/name#112`.
fn refers(word: &str, reference: &str) -> bool {
    reference.strip_suffix(word).is_some_and(|before| before.is_empty() || before.ends_with('/') || word.starts_with(['#', '!']))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(url: &str) -> Thread {
        let read: workit_forge::Thread = url.parse().unwrap();
        Thread { url: read.to_string(), reference: read.reference(), pull: true, number: read.number, state: None, checks: None }
    }

    #[test]
    fn a_work_is_found_when_every_word_matches_something_of_it() {
        let threads = ["https://github.com/Owner/Name/pull/123", "https://gitlab.example.com/group/sub/name/-/merge_requests/12"].map(thread);
        let body = "## Goal\nStage 4 record의 병목을 찾는다. See #77 and other/repo.";
        let subject = Subject { id: "n1hw1h", project: "DexEngine", title: "Attention 병목 분석", body, threads: &threads };
        let found = |query: &str| Query::new(query).matches(&subject);

        for query in [
            "attention", "병목", "찾는다", "stage RECORD", "n1hw1h", "dexengine 분석", "  병목  ",
            "#123", "owner/name#123", "name#123", "!12", "group/sub/name!12",
            "https://github.com/owner/name/pull/123/files#diff", "https://gitlab.example.com/group/sub/name/-/merge_requests/12",
            "owner/name", "group/sub", "other/repo", "#123 dexengine",
        ] {
            assert!(found(query), "{query}");
        }
        for query in [
            "flash", "attention flash", "#123 flash",
            "#12", "#23", "#1234", "!123", "ner/name#123", "other/name#123",
            "https://github.com/owner/name/pull/12", "https://github.com/owner/name/issues/123",
        ] {
            assert!(!found(query), "{query}");
        }
        assert!(!found("#77"), "a thread its brief only mentions is not one it watches");
    }

    #[test]
    fn a_mark_without_a_number_is_text() {
        assert_eq!(["#", "c#", "done!", "123"].map(Term::new), ["#", "c#", "done!", "123"].map(|word| Term::Text(word.into())));
    }
}
