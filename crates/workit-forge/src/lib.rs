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

use jiff::Timestamp;
use workit_core::watch::Snapshot;

pub use address::{Kind, Repository, Site, Thread};
pub use http::Etag;

use http::{Auth, Http};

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

pub enum Fetched {
    /// Still what the ETag named.
    Unchanged,
    Changed { snapshot: Snapshot, etag: Option<Etag> },
}

pub struct Forge {
    http: Http,
    /// Each host's token, read once; none to ask without one.
    tokens: Mutex<BTreeMap<String, Option<Auth>>>,
}

impl Forge {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Forge {
        Forge { http: Http::new(), tokens: Mutex::default() }
    }

    /// What the thread is now, unless it is still what `etag` names.
    pub fn get(&self, thread: &Thread, etag: Option<&Etag>) -> Result<Fetched, Error> {
        let auth = self.auth(&thread.repository);
        let found = match thread.repository.site {
            Site::GitHub => github::get(&self.http, thread, auth.as_ref(), etag)?,
            Site::GitLab => gitlab::get(&self.http, thread, auth.as_ref(), etag)?,
        };
        Ok(found.map_or(Fetched::Unchanged, |(snapshot, etag)| Fetched::Changed { snapshot, etag }))
    }

    /// The pull requests made from the repository's branch, of any state.
    pub fn pull_requests(&self, repository: &Repository, branch: &str) -> Result<Vec<Thread>, Error> {
        let auth = self.auth(repository);
        match repository.site {
            Site::GitHub => github::pull_requests(&self.http, repository, branch, auth.as_ref()),
            Site::GitLab => gitlab::pull_requests(&self.http, repository, branch, auth.as_ref()),
        }
    }

    /// The issues and pull requests of the repository that changed since.
    pub fn changed_since(&self, repository: &Repository, since: Timestamp) -> Result<Vec<Thread>, Error> {
        let auth = self.auth(repository);
        match repository.site {
            Site::GitHub => github::changed_since(&self.http, repository, since, auth.as_ref()),
            Site::GitLab => gitlab::changed_since(&self.http, repository, since, auth.as_ref()),
        }
    }

    fn auth(&self, repository: &Repository) -> Option<Auth> {
        let mut tokens = self.tokens.lock().expect("no one panics holding the tokens");
        let token = tokens.entry(repository.host.clone()).or_insert_with(|| match repository.site {
            Site::GitHub => github::auth(&repository.host),
            Site::GitLab => gitlab::auth(&repository.host),
        });
        token.clone()
    }
}
