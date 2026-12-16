//! Where an issue, a pull request or a repository lives, read from its
//! address. A thread's page tells GitHub from GitLab by its shape, so a
//! self-hosted one is known too; a repository's clone address has no such
//! shape, and is known by its host's name.

use std::fmt;
use std::str::FromStr;

use crate::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Site {
    GitHub,
    GitLab,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Repository {
    pub site: Site,
    pub host: String,
    /// `owner/name` on GitHub, `group/subgroup/name` on GitLab.
    pub project: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Issue,
    PullRequest,
}

/// An issue or a pull request: one conversation on a forge.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Thread {
    pub repository: Repository,
    pub kind: Kind,
    pub number: u64,
}

impl FromStr for Thread {
    type Err = Error;

    /// A thread's page: `https://<host>/<owner>/<name>/pull/<n>` or
    /// `.../issues/<n>` on GitHub, `https://<host>/<project>/-/merge_requests/<n>`,
    /// `.../-/issues/<n>` or `.../-/work_items/<n>` on GitLab.
    fn from_str(url: &str) -> Result<Thread, Error> {
        let not_a_thread = || Error::Address(url.to_owned());
        let (host, segments) = page(url).ok_or_else(not_a_thread)?;
        let (site, project, kind, number) = match segments.iter().position(|segment| *segment == "-") {
            Some(dash) => (Site::GitLab, &segments[..dash], segments.get(dash + 1), segments.get(dash + 2)),
            None if segments.len() >= 4 => (Site::GitHub, &segments[..2], segments.get(2), segments.get(3)),
            None => return Err(not_a_thread()),
        };
        let kind = match (site, kind.copied()) {
            (Site::GitHub, Some("pull")) | (Site::GitLab, Some("merge_requests")) => Kind::PullRequest,
            (Site::GitHub, Some("issues")) | (Site::GitLab, Some("issues" | "work_items")) => Kind::Issue,
            _ => return Err(not_a_thread()),
        };
        let number = number.and_then(|number| number.parse().ok()).ok_or_else(not_a_thread)?;
        if project.is_empty() {
            return Err(not_a_thread());
        }
        let repository = Repository { site, host: host.to_owned(), project: project.join("/") };
        Ok(Thread { repository, kind, number })
    }
}

impl Thread {
    /// How the forge refers to it in text: `owner/name#12` on GitHub,
    /// `group/name!12` for a GitLab merge request and `group/name#12` for
    /// its issue.
    pub fn reference(&self) -> String {
        let mark = match (self.repository.site, self.kind) {
            (Site::GitLab, Kind::PullRequest) => '!',
            _ => '#',
        };
        format!("{}{mark}{}", self.repository.project, self.number)
    }
}

impl fmt::Display for Thread {
    /// Its page, the one spelling every address of it reads back as.
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let Repository { site, host, project } = &self.repository;
        let path = match (site, self.kind) {
            (Site::GitHub, Kind::PullRequest) => "pull",
            (Site::GitHub, Kind::Issue) => "issues",
            (Site::GitLab, Kind::PullRequest) => "-/merge_requests",
            (Site::GitLab, Kind::Issue) => "-/issues",
        };
        write!(f, "https://{host}/{project}/{path}/{}", self.number)
    }
}

impl FromStr for Repository {
    type Err = Error;

    /// A clone address: `https://<host>/<project>`, `ssh://git@<host>/<project>`
    /// or `git@<host>:<project>`, with or without `.git`.
    fn from_str(url: &str) -> Result<Repository, Error> {
        let not_a_repository = || Error::Repository(url.to_owned());
        let (host, path) = clone_location(url).ok_or_else(not_a_repository)?;
        let site = match host {
            "github.com" => Site::GitHub,
            host if host.contains("gitlab") => Site::GitLab,
            _ => return Err(not_a_repository()),
        };
        let project = path.trim_matches('/').trim_end_matches(".git");
        if project.is_empty() {
            return Err(not_a_repository());
        }
        Ok(Repository { site, host: host.to_owned(), project: project.to_owned() })
    }
}

/// The host of a web page and the segments of its path.
fn page(url: &str) -> Option<(&str, Vec<&str>)> {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let rest = rest.split(['?', '#']).next()?;
    let (host, path) = rest.split_once('/')?;
    Some((host, path.split('/').filter(|segment| !segment.is_empty()).collect()))
}

fn clone_location(url: &str) -> Option<(&str, &str)> {
    let scheme = ["https://", "http://", "ssh://"].iter().find_map(|scheme| url.strip_prefix(scheme));
    let (authority, path) = match scheme {
        Some(rest) => rest.split_once('/')?,
        None => url.split_once(':')?,
    };
    let host = authority.rsplit('@').next()?.split(':').next()?;
    Some((host, path))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(url: &str) -> Thread {
        url.parse().unwrap()
    }

    #[test]
    fn a_page_names_its_thread() {
        assert_eq!(thread("https://github.com/cli/cli/issues/7").reference(), "cli/cli#7");
        assert_eq!(thread("https://gitlab.example.com/group/sub/name/-/merge_requests/12").reference(), "group/sub/name!12");
        let pull = thread("https://github.com/cli/cli/pull/9000/files");
        assert_eq!((pull.repository.site, pull.repository.project.as_str()), (Site::GitHub, "cli/cli"));
        assert_eq!((pull.kind, pull.number), (Kind::PullRequest, 9000));

        let request = thread("https://gitlab.example.com/group/sub/name/-/merge_requests/12#note_3");
        assert_eq!((request.repository.site, request.repository.project.as_str()), (Site::GitLab, "group/sub/name"));
        assert_eq!((request.kind, request.number), (Kind::PullRequest, 12));
    }

    #[test]
    fn every_spelling_of_a_thread_reads_back_as_one() {
        let issue = thread("https://gitlab.com/gitlab-org/cli/-/work_items/8874");
        assert_eq!(issue, thread("https://gitlab.com/gitlab-org/cli/-/issues/8874"));
        assert_eq!(thread(&issue.to_string()), issue);
    }

    #[test]
    fn what_is_no_thread_is_refused() {
        for url in [
            "https://github.com/cli/cli",
            "https://github.com/cli/cli/pull/latest",
            "https://github.com/cli/cli/discussions/1",
            "https://gitlab.com/-/issues/1",
            "github.com/cli/cli/pull/1",
        ] {
            assert!(url.parse::<Thread>().is_err(), "{url}");
        }
    }

    #[test]
    fn a_clone_address_names_its_repository() {
        let github = Repository { site: Site::GitHub, host: "github.com".into(), project: "cli/cli".into() };
        for url in ["https://github.com/cli/cli.git", "git@github.com:cli/cli.git", "ssh://git@github.com:22/cli/cli"] {
            assert_eq!(url.parse::<Repository>().unwrap(), github, "{url}");
        }
        let gitlab: Repository = "git@gitlab.example.com:group/sub/name.git".parse().unwrap();
        assert_eq!((gitlab.site, gitlab.project.as_str()), (Site::GitLab, "group/sub/name"));
        assert!("https://example.com/owner/name".parse::<Repository>().is_err());
    }
}
