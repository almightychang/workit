//! What GitHub and GitLab share over HTTP: a token in a header, an ETag
//! that answers 304 while nothing changed, rate limits, lists paged by
//! `Link: <...>; rel="next"`, and queries sent as JSON.

use std::time::Duration;

use jiff::Timestamp;
use serde::Serialize;
use serde::de::DeserializeOwned;
use ureq::http::{HeaderMap, Response, StatusCode};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, Body, RequestBuilder};

use crate::{Error, Left};

const TIMEOUT: Duration = Duration::from_secs(30);
const PAGE: &str = "100";

/// A token, in the header its forge reads it from, and the login of whom
/// it is, once asked. It has no `Debug`, so no log prints it.
#[derive(Clone)]
pub struct Auth {
    pub header: &'static str,
    pub value: String,
    pub owner: Option<String>,
}

/// What the server said a response was, to ask next time whether it changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Etag(String);

/// A resource as last read, and its ETag.
pub trait Read: Sized {
    fn etag(&self) -> Option<&Etag>;
}

impl Read for Etag {
    fn etag(&self) -> Option<&Etag> {
        Some(self)
    }
}

pub struct Http {
    agent: Agent,
}

impl Http {
    /// Talks TLS through the system's OpenSSL and its certificates.
    pub fn new() -> Http {
        let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
        let config = Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .user_agent("workit")
            .timeout_global(Some(TIMEOUT))
            .build();
        Http { agent: config.into() }
    }

    /// The resource and its ETag, or none while it is still what `last`
    /// was read as.
    pub fn get<T: DeserializeOwned>(&self, url: &str, auth: Option<&Auth>, last: Option<&impl Read>) -> Result<Option<(T, Option<Etag>)>, Error> {
        let mut request = self.request(url, auth);
        if let Some(Etag(etag)) = last.and_then(Read::etag) {
            request = request.header("If-None-Match", etag);
        }
        let mut response = answered(url, request.call()?)?;
        if response.status() == StatusCode::NOT_MODIFIED {
            return Ok(None);
        }
        let etag = header(response.headers(), "etag").map(|etag| Etag(etag.to_owned()));
        Ok(Some((response.body_mut().read_json()?, etag)))
    }

    /// The resource, asked with no ETag.
    pub fn fetch<T: DeserializeOwned>(&self, url: &str, auth: Option<&Auth>) -> Result<T, Error> {
        let found = self.get(url, auth, None::<&Etag>)?;
        found.map(|(found, _)| found).ok_or_else(|| Error::Status { url: url.to_owned(), status: 304, message: "not modified, though no ETag was sent".into() })
    }

    /// Every item of a list, page after page.
    pub fn list<T: DeserializeOwned>(&self, url: &str, query: &[(&str, &str)], auth: Option<&Auth>) -> Result<Vec<T>, Error> {
        let first = query.iter().fold(self.request(url, auth).query("per_page", PAGE), |request, (key, value)| {
            request.query(*key, *value)
        });
        let mut response = answered(url, first.call()?)?;
        let mut items = Vec::new();
        loop {
            items.extend(response.body_mut().read_json::<Vec<T>>()?);
            let Some(next) = header(response.headers(), "link").and_then(next_page) else { return Ok(items) };
            response = answered(&next, self.request(&next, auth).call()?)?;
        }
    }

    /// The answer to a query sent as JSON, and how much of the limit it
    /// left.
    pub fn post<T: DeserializeOwned>(&self, url: &str, query: &impl Serialize, auth: Option<&Auth>) -> Result<(T, Option<Left>), Error> {
        let request = authorized(self.agent.post(url).header("Accept", "application/json"), auth);
        let mut response = answered(url, request.send_json(query)?)?;
        let left = left(response.headers());
        Ok((response.body_mut().read_json()?, left))
    }

    fn request(&self, url: &str, auth: Option<&Auth>) -> RequestBuilder<ureq::typestate::WithoutBody> {
        authorized(self.agent.get(url).header("Accept", "application/json"), auth)
    }
}

fn authorized<B>(request: RequestBuilder<B>, auth: Option<&Auth>) -> RequestBuilder<B> {
    match auth {
        Some(auth) => request.header(auth.header, &auth.value),
        None => request,
    }
}

/// The response, if the forge answered the request rather than refused it.
/// One that leaves none of the limit is a refusal too: GitHub answers a
/// GraphQL query past its limit with 200.
fn answered(url: &str, response: Response<Body>) -> Result<Response<Body>, Error> {
    let status = response.status();
    let headers = response.headers();
    let exhausted = ["x-ratelimit-remaining", "ratelimit-remaining"].iter().any(|name| header(headers, name) == Some("0"));
    if exhausted || status == StatusCode::TOO_MANY_REQUESTS || (status == StatusCode::FORBIDDEN && header(headers, "retry-after").is_some()) {
        return Err(Error::Limited { url: url.to_owned(), retry_after: retry_after(headers) });
    }
    if status.is_success() || status == StatusCode::NOT_MODIFIED {
        return Ok(response);
    }
    let message = response.into_body().read_to_string().unwrap_or_default();
    Err(Error::Status { url: url.to_owned(), status: status.as_u16(), message })
}

/// How long the forge asks to wait: `Retry-After` seconds, or until the
/// limit resets.
fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    if let Some(seconds) = header(headers, "retry-after").and_then(|seconds| seconds.parse().ok()) {
        return Some(Duration::from_secs(seconds));
    }
    let reset: i64 = ["x-ratelimit-reset", "ratelimit-reset"].iter().find_map(|name| header(headers, name)?.parse().ok())?;
    Some(Duration::from_secs(reset.saturating_sub(Timestamp::now().as_second()).max(0) as u64))
}

fn left(headers: &HeaderMap) -> Option<Left> {
    let remaining = header(headers, "x-ratelimit-remaining")?.parse().ok()?;
    let reset = Timestamp::from_second(header(headers, "x-ratelimit-reset")?.parse().ok()?).ok()?;
    Some(Left { remaining, reset })
}

fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers.get(name)?.to_str().ok()
}

/// The `rel="next"` address of a `Link` header.
fn next_page(link: &str) -> Option<String> {
    link.split(',').find(|part| part.contains(r#"rel="next""#)).and_then(|part| {
        let (_, rest) = part.split_once('<')?;
        let (url, _) = rest.split_once('>')?;
        Some(url.to_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_next_page_is_read_from_the_link_header() {
        let link = r#"<https://api.github.com/x?page=1>; rel="prev", <https://api.github.com/x?page=3>; rel="next""#;
        assert_eq!(next_page(link).as_deref(), Some("https://api.github.com/x?page=3"));
        assert_eq!(next_page(r#"<https://api.github.com/x?page=1>; rel="first""#), None);
    }
}
