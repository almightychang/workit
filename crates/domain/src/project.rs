use std::fmt;
use std::str::FromStr;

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
            "invalid project name: {:?} (start with a letter or digit, then letters, digits, '-', '_', '.')",
            self.0
        )
    }
}

impl std::error::Error for InvalidProject {}

impl FromStr for Project {
    type Err = InvalidProject;

    fn from_str(s: &str) -> Result<Project, InvalidProject> {
        let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
        let starts_well = s.starts_with(|c: char| c.is_ascii_alphanumeric());
        if starts_well && s.chars().all(allowed) {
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
    fn project_names_are_single_visible_folder_names() {
        for name in ["flashinfer", "zed-gstreamer", "mujoco_warp", "gst.plugins"] {
            assert!(name.parse::<Project>().is_ok(), "{name}");
        }
        for name in ["", ".git", "_", "-x", "a/b", "..", "with space"] {
            assert!(name.parse::<Project>().is_err(), "{name}");
        }
    }
}
