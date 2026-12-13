use std::fmt;
use std::str::FromStr;

/// A repository by its full name, `owner/repo`; workit keeps its clone in a
/// folder of the same path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Project(String);

impl fmt::Display for Project {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug)]
pub struct InvalidProject(String);

impl fmt::Display for InvalidProject {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "invalid project name: {:?} (owner/repo, each starting with a letter or digit, then letters, digits, '-', '_', '.')",
            self.0
        )
    }
}

impl std::error::Error for InvalidProject {}

impl FromStr for Project {
    type Err = InvalidProject;

    fn from_str(s: &str) -> Result<Project, InvalidProject> {
        let is_name = |part: &str| {
            part.starts_with(|c: char| c.is_ascii_alphanumeric())
                && part.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        };
        if s.split_once('/').is_some_and(|(owner, repo)| is_name(owner) && is_name(repo)) {
            Ok(Project(s.to_owned()))
        } else {
            Err(InvalidProject(s.to_owned()))
        }
    }
}

serde_plain::derive_serialize_from_display!(Project);
serde_plain::derive_deserialize_from_fromstr!(Project, "a project name");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_names_are_an_owner_and_a_repo() {
        for name in ["flashinfer-ai/flashinfer", "google-deepmind/mujoco_warp", "a/gst.plugins"] {
            assert!(name.parse::<Project>().is_ok(), "{name}");
        }
        for name in ["", "flashinfer", "a/b/c", "a/", "/b", "a/.git", "../b", "a/..", "a/with space"] {
            assert!(name.parse::<Project>().is_err(), "{name}");
        }
    }
}
