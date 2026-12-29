use std::str::FromStr;

use workit_core::{InvalidProjectName, ProjectName, Status};
use workit_protocol::Listed;

#[derive(Debug, Clone, PartialEq)]
pub enum Term {
    Status(Vec<Status>),
    Project(Vec<ProjectName>),
    Blocked(Vec<bool>),
}

impl Term {
    pub fn matches(&self, work: &Listed) -> bool {
        match self {
            Term::Status(statuses) => statuses.contains(&work.status),
            Term::Project(names) => names.iter().any(|name| name.to_string() == work.project),
            Term::Blocked(blocked) => blocked.contains(&work.blocked),
        }
    }
}

impl FromStr for Term {
    type Err = String;

    fn from_str(s: &str) -> Result<Term, String> {
        let (key, values) = s.split_once(':').ok_or("expected key:value")?;
        let values = values.split(',');
        match key {
            "status" => values.map(parse_status).collect::<Result<_, _>>().map(Term::Status),
            "project" => values.map(parse_project).collect::<Result<_, _>>().map(Term::Project),
            "blocked" => values.map(parse_blocked).collect::<Result<_, _>>().map(Term::Blocked),
            _ => Err(format!("unknown key {key:?} (use status, project or blocked)")),
        }
    }
}

fn parse_status(value: &str) -> Result<Status, String> {
    value.parse::<Status>().map_err(|error| error.to_string())
}

fn parse_blocked(value: &str) -> Result<bool, String> {
    match value {
        "yes" => Ok(true),
        "no" => Ok(false),
        _ => Err(format!("blocked is yes or no, not {value:?}")),
    }
}

fn parse_project(value: &str) -> Result<ProjectName, String> {
    value.parse().map_err(|error: InvalidProjectName| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_after_the_key_are_alternatives() {
        let term: Term = "project:flashinfer-ai/flashinfer,workit".parse().unwrap();
        assert_eq!(term, Term::Project(vec!["flashinfer-ai/flashinfer".parse().unwrap(), "workit".parse().unwrap()]));

        let term: Term = "status:queued,processing".parse().unwrap();
        assert_eq!(term, Term::Status(vec![Status::Queued, Status::Processing]));
    }

    #[test]
    fn unknown_keys_and_values_are_refused() {
        for text in ["status", "owner:sam", "status:doing", "project:", "blocked:true"] {
            assert!(text.parse::<Term>().is_err(), "{text}");
        }
    }
}
