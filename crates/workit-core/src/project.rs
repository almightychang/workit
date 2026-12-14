use std::fmt;
use std::str::FromStr;

use crate::{Decision, Effect, ProjectId, Refused, State, Url, Write, refused};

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

pub fn add(state: &State, id: ProjectId, project: Project) -> Result<Decision, Refused> {
    if state.projects.contains_key(&id) {
        return Err(refused!("project {id} already exists"));
    }
    check_name_free(state, &project.name)?;
    Ok(Decision {
        effects: vec![Effect::Clone { project: id, url: project.url.clone() }],
        writes: vec![Write::PutProject(id, project)],
    })
}

pub fn rename(state: &State, id: ProjectId, name: ProjectName) -> Result<Decision, Refused> {
    let mut project = state.projects.get(&id).ok_or(refused!("no project {id}"))?.clone();
    if project.name != name {
        check_name_free(state, &name)?;
    }
    project.name = name;
    Ok(Decision { writes: vec![Write::PutProject(id, project)], effects: vec![] })
}

pub(crate) fn check_known(state: &State, project: Option<ProjectId>) -> Result<(), Refused> {
    match project {
        Some(id) if !state.projects.contains_key(&id) => Err(refused!("no project {id}")),
        _ => Ok(()),
    }
}

fn check_name_free(state: &State, name: &ProjectName) -> Result<(), Refused> {
    match state.project_named(name) {
        Some(_) => Err(refused!("another project is named {name}")),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(name: &str) -> ProjectName {
        name.parse().unwrap()
    }

    fn stored(mut state: State, decision: Decision) -> State {
        decision.writes.iter().for_each(|write| state.apply(write));
        state
    }

    #[test]
    fn project_names_stay_unique_and_renaming_keeps_the_id() {
        let (first, second) = (ProjectId::new(), ProjectId::new());
        let project = |name: &str| Project { name: named(name), url: "url".into() };
        let state = State::default();
        let state = stored(state.clone(), add(&state, first, project("a")).unwrap());

        assert!(add(&state, second, project("a")).is_err());
        let state = stored(state.clone(), add(&state, second, project("b")).unwrap());
        assert!(rename(&state, second, named("a")).is_err());
        let state = stored(state.clone(), rename(&state, first, named("a")).unwrap());
        let state = stored(state.clone(), rename(&state, first, named("c")).unwrap());

        assert_eq!(state.project_named(&named("c")), Some(first));
        assert_eq!(state.project_named(&named("a")), None);
    }
}
