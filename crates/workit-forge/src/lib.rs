//! The forges workit watches, GitHub and GitLab, through their REST APIs:
//! what an issue or a pull request is now, and which ones a repository has.
//! It asks and turns the answers into the core's values; it decides
//! nothing.

mod address;
mod github;
mod gitlab;
mod http;

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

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
    #[error(transparent)]
    Http(#[from] ureq::Error),
}

/// What a thread was when last fetched, and the ETags of what it was read
/// from, so the next fetch is told cheaply what did not change.
#[derive(Debug, Clone)]
pub struct Memo {
    snapshot: Snapshot,
    etag: Option<Etag>,
    /// A GitHub pull request's CI, read apart from it.
    ci: Option<github::Ci>,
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
    let owner = auth.and_then(|auth| auth.owner.as_deref());
    authors.into_iter().filter(|author| owner.is_none() || *author != owner).count() as u32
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

    /// What the thread is now, asking only for what may have changed since
    /// `last`.
    pub fn get(&self, thread: &Thread, last: Option<&Memo>) -> Result<Memo, Error> {
        let auth = self.auth(&thread.repository);
        match thread.repository.site {
            Site::GitHub => github::get(&self.http, thread, auth.as_ref(), last),
            Site::GitLab => gitlab::get(&self.http, thread, auth.as_ref(), last),
        }
    }

    /// The pull requests made from the repository's branch, of any state.
    pub fn pull_requests(&self, repository: &Repository, branch: &str) -> Result<Vec<Thread>, Error> {
        let auth = self.auth(repository);
        match repository.site {
            Site::GitHub => github::pull_requests(&self.http, repository, branch, auth.as_ref()),
            Site::GitLab => gitlab::pull_requests(&self.http, repository, branch, auth.as_ref()),
        }
    }

    fn auth(&self, repository: &Repository) -> Option<Auth> {
        let mut tokens = self.tokens.lock().expect("no one panics holding the tokens");
        let token = tokens.entry(repository.host.clone()).or_insert_with(|| match repository.site {
            Site::GitHub => github::auth(&self.http, &repository.host),
            Site::GitLab => gitlab::auth(&self.http, &repository.host),
        });
        token.clone()
    }
}
