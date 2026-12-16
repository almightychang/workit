//! The forges workit watches: GitHub through its GraphQL API, a look's
//! threads and branches in a few queries, and GitLab through its REST API,
//! one at a time. It asks what an issue or a pull request is now, and which
//! ones a branch has, and turns the answers into the core's values; it
//! decides nothing.

mod address;
mod github;
mod gitlab;
mod http;

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use jiff::Timestamp;
use workit_core::watch::Snapshot;

pub use address::{Kind, Repository, Site, Thread};

use http::{Auth, Etag, Http};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0} is not the page of a GitHub or GitLab issue or pull request")]
    Address(String),
    #[error("{0} is not the address of a GitHub or GitLab repository")]
    Repository(String),
    #[error("{url}: rate limited{}", retry_after.map(|wait| format!(", retry in {}s", wait.as_secs())).unwrap_or_default())]
    Limited { url: String, retry_after: Option<Duration> },
    #[error("{url}: {status} {message}")]
    Status { url: String, status: u16, message: String },
    #[error("{url}: {message}")]
    Query { url: String, message: String },
    #[error(transparent)]
    Http(#[from] ureq::Error),
}

/// What a thread was when last fetched, and the ETag of what it was read
/// from, so the next fetch is told cheaply what did not change.
#[derive(Debug, Clone)]
pub struct Memo {
    snapshot: Snapshot,
    etag: Option<Etag>,
}

impl Memo {
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
}

impl http::Read for Memo {
    fn etag(&self) -> Option<&Etag> {
        self.etag.as_ref()
    }
}

/// What `last` was read as, which a 304 says the resource still is.
fn unchanged<T: Clone>(last: Option<&T>, url: &str) -> Result<T, Error> {
    let message = "not modified, though no ETag was sent".to_owned();
    last.cloned().ok_or_else(|| Error::Status { url: url.to_owned(), status: 304, message })
}

/// How many of the written things someone other than the token's owner
/// wrote, so what the owner or their agent wrote is no news to them; all
/// of them, while the owner is not known.
fn by_others<'a>(auth: Option<&Auth>, authors: impl IntoIterator<Item = Option<&'a str>>) -> u32 {
    authors.into_iter().filter(|author| by_other(auth, *author)).count() as u32
}

fn by_other(auth: Option<&Auth>, author: Option<&str>) -> bool {
    let owner = auth.and_then(|auth| auth.owner.as_deref());
    owner.is_none() || author != owner
}

/// How much of a host's rate limit is left, and when it is whole again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Left {
    pub remaining: u64,
    pub reset: Timestamp,
}

/// What one look found, each thread and branch under the key it was asked
/// with: a thread or a branch that could not be read is left out, and why
/// is among what failed.
pub struct Found<T, B> {
    pub threads: Vec<(T, Memo)>,
    pub branches: Vec<(B, Vec<Thread>)>,
    pub failed: Vec<Error>,
    /// Each GitHub host's GraphQL limit, as its last answer left it.
    pub left: Vec<Left>,
}

impl<T, B> Found<T, B> {
    fn new() -> Found<T, B> {
        Found { threads: Vec::new(), branches: Vec::new(), failed: Vec::new(), left: Vec::new() }
    }

    /// Notes the failure, and whether the host must be asked no more.
    fn note(&mut self, error: Error) -> bool {
        let limited = matches!(error, Error::Limited { .. });
        self.failed.push(error);
        limited
    }
}

/// What a look asks of one host.
struct Asked<T, B> {
    threads: Vec<(T, Thread, Option<Memo>)>,
    branches: Vec<(B, Repository, String)>,
}

impl<T, B> Asked<T, B> {
    /// What is asked of the repository's host.
    fn of<'a>(hosts: &'a mut BTreeMap<(Site, String), Asked<T, B>>, repository: &Repository) -> &'a mut Asked<T, B> {
        hosts.entry((repository.site, repository.host.clone())).or_insert_with(|| Asked { threads: Vec::new(), branches: Vec::new() })
    }
}

/// Whether there is a token for github.com or for a GitLab host, without
/// which a private repository's threads cannot be read.
pub fn signed_in() -> bool {
    github::token("github.com").is_some() || gitlab::token().is_some()
}

pub struct Forge {
    http: Http,
    /// Each host's token and whose it is, read once; none to ask without
    /// one.
    tokens: Mutex<BTreeMap<String, Option<Auth>>>,
}

impl Forge {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Forge {
        Forge { http: Http::new(), tokens: Mutex::default() }
    }

    /// What the threads are now, asking only for what may have changed
    /// since their memos, and the pull requests made from the branches, of
    /// any state. A host that asks to wait is asked no more.
    pub fn look<T, B>(&self, threads: Vec<(T, Thread, Option<Memo>)>, branches: Vec<(B, Repository, String)>) -> Found<T, B> {
        let mut hosts: BTreeMap<(Site, String), Asked<T, B>> = BTreeMap::new();
        for (key, thread, last) in threads {
            Asked::of(&mut hosts, &thread.repository).threads.push((key, thread, last));
        }
        for (key, repository, branch) in branches {
            Asked::of(&mut hosts, &repository).branches.push((key, repository, branch));
        }
        let mut found = Found::new();
        for ((site, host), asked) in hosts {
            let auth = self.auth(site, &host);
            match site {
                Site::GitHub => github::look(&self.http, &host, auth.as_ref(), asked, &mut found),
                Site::GitLab => gitlab::look(&self.http, auth.as_ref(), asked, &mut found),
            }
        }
        found
    }

    fn auth(&self, site: Site, host: &str) -> Option<Auth> {
        let mut tokens = self.tokens.lock().expect("no one panics holding the tokens");
        let token = tokens.entry(host.to_owned()).or_insert_with(|| match site {
            Site::GitHub => github::auth(&self.http, host),
            Site::GitLab => gitlab::auth(&self.http, host),
        });
        token.clone()
    }
}
