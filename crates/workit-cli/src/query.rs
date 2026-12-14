use std::str::FromStr;

use workit_core::{State, InvalidProjectName, ProjectName, Status, Ticket};

const NO_PROJECT: &str = "_";

#[derive(Debug, Clone, PartialEq)]
pub enum Term {
    Status(Vec<Status>),
    Project(Vec<Option<ProjectName>>),
}

impl Term {
    pub fn matches(&self, ticket: &Ticket, state: &State) -> bool {
        match self {
            Term::Status(statuses) => statuses.contains(&ticket.status),
            Term::Project(names) => names.contains(&ticket.project.map(|id| state.projects[&id].name.clone())),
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
            _ => Err(format!("unknown key {key:?} (use status or project)")),
        }
    }
}

fn parse_status(value: &str) -> Result<Status, String> {
    value.parse::<Status>().map_err(|error| error.to_string())
}

fn parse_project(value: &str) -> Result<Option<ProjectName>, String> {
    match value {
        NO_PROJECT => Ok(None),
        name => name.parse().map(Some).map_err(|error: InvalidProjectName| error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_after_the_key_are_alternatives_and_underscore_means_no_project() {
        let term: Term = "project:flashinfer-ai/flashinfer,_".parse().unwrap();
        let flashinfer = Some("flashinfer-ai/flashinfer".parse().unwrap());
        assert_eq!(term, Term::Project(vec![flashinfer, None]));

        let term: Term = "status:to-do,in-progress".parse().unwrap();
        assert_eq!(term, Term::Status(vec![Status::ToDo, Status::InProgress]));
    }

    #[test]
    fn unknown_keys_and_values_are_refused() {
        for text in ["status", "owner:sam", "status:doing", "project:"] {
            assert!(text.parse::<Term>().is_err(), "{text}");
        }
    }
}
