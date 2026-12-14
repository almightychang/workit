use std::fmt;
use std::str::FromStr;

use crate::domain::Url;

/// A repository workit clones. Its id names it everywhere; its name is for
/// people, who may change it at any time.
#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    pub name: ProjectName,
    pub url: Url,
}

/// Any one line of text, unique among projects.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProjectName(String);

impl fmt::Display for ProjectName {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug)]
pub struct InvalidProjectName(String);

impl fmt::Display for InvalidProjectName {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "invalid project name: {:?} (one line of text)", self.0)
    }
}

impl std::error::Error for InvalidProjectName {}

impl FromStr for ProjectName {
    type Err = InvalidProjectName;

    fn from_str(s: &str) -> Result<ProjectName, InvalidProjectName> {
        if s.trim().is_empty() || s.contains(char::is_control) {
            Err(InvalidProjectName(s.to_owned()))
        } else {
            Ok(ProjectName(s.to_owned()))
        }
    }
}

serde_plain::derive_serialize_from_display!(ProjectName);
serde_plain::derive_deserialize_from_fromstr!(ProjectName, "a project name");
