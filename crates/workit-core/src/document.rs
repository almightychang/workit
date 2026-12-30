//! What a Work keeps beside its brief and outside its branch: a few small
//! text files to share, such as a report or what reproduces a finding. The
//! branch goes out with the change; documents stay. They are text, so the
//! server keeps them; the core says what one may be and who may write it.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::work::{self, Actor};
use crate::{Refused, State, WorkId, refused};

pub const MOST_BYTES: usize = 128 * 1024;
pub const MOST_PER_WORK: usize = 32;

/// A file name: letters, digits, `.`, `-` and `_`, not starting with `.`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Name(String);

impl FromStr for Name {
    type Err = Refused;

    fn from_str(name: &str) -> Result<Name, Refused> {
        let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_');
        match !name.is_empty() && !name.starts_with('.') && name.chars().all(allowed) {
            true => Ok(Name(name.to_owned())),
            false => Err(refused!("{name:?} is not a document name: letters, digits, '.', '-' and '_', not starting with '.'")),
        }
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

serde_plain::derive_serialize_from_display!(Name);
serde_plain::derive_deserialize_from_fromstr!(Name, "a document's name");

/// A Work's document as others point to it: `<work>/<name>`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Reference {
    pub work: WorkId,
    pub name: Name,
}

impl FromStr for Reference {
    type Err = Refused;

    fn from_str(reference: &str) -> Result<Reference, Refused> {
        let (work, name) = reference.split_once('/').ok_or(refused!("{reference:?} is not <work>/<name>"))?;
        Ok(Reference { work: work.into(), name: name.parse()? })
    }
}

impl fmt::Display for Reference {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}/{}", self.work, self.name)
    }
}

/// The bytes as a document's text: UTF-8, at most `MOST_BYTES` long.
pub fn text(bytes: Vec<u8>) -> Result<String, Refused> {
    if bytes.len() > MOST_BYTES {
        return Err(refused!("a document holds at most {} KiB; keep only the part that matters", MOST_BYTES / 1024));
    }
    String::from_utf8(bytes).map_err(|_| refused!("a document is UTF-8 text"))
}

/// Keeps the document, a new one only while its Work has room.
pub fn write(state: &mut State, actor: &Actor, document: Reference) -> Result<(), Refused> {
    check_writer(state, actor, &document.work)?;
    let kept = state.documents.iter().filter(|kept| kept.work == document.work).count();
    if !state.documents.contains(&document) && kept >= MOST_PER_WORK {
        return Err(refused!("{} keeps {MOST_PER_WORK} documents already; delete one first", document.work));
    }
    state.documents.insert(document);
    Ok(())
}

pub fn delete(state: &mut State, actor: &Actor, document: &Reference) -> Result<(), Refused> {
    check_writer(state, actor, &document.work)?;
    match state.documents.remove(document) {
        true => Ok(()),
        false => Err(refused!("no document {document}")),
    }
}

/// The Work's documents are written as its brief is: not once it is
/// finished, and while its agent runs only from its own sandboxes.
fn check_writer(state: &State, actor: &Actor, id: &WorkId) -> Result<(), Refused> {
    if state.is_finished(id) {
        return Err(refused!("{id} is finished; reopen it first"));
    }
    work::check_changer(state, actor, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Project, ProjectId, Status, Work, Workspace, workspace};

    #[test]
    fn a_reference_is_a_work_and_a_plain_file_name() {
        let reference: Reference = "ab12cd/repro.sh".parse().unwrap();
        assert_eq!((reference.work.to_string(), reference.name.to_string()), ("ab12cd".into(), "repro.sh".into()));
        for wrong in ["ab12cd", "ab12cd/", "ab12cd/.hidden", "ab12cd/logs/run.log", "ab12cd/a b.md"] {
            assert!(wrong.parse::<Reference>().is_err(), "{wrong}");
        }
    }

    #[test]
    fn a_document_is_small_text() {
        assert!(text(vec![b'a'; MOST_BYTES]).is_ok());
        assert!(text(vec![b'a'; MOST_BYTES + 1]).is_err());
        assert!(text(vec![0xff, 0xfe]).is_err());
    }

    fn with_a_work() -> (State, WorkId) {
        let (project, id) = (ProjectId::new(), WorkId::new());
        let mut state = State::default();
        state.projects.insert(project.clone(), Project { name: "repo".parse().unwrap(), url: "url".into() });
        state.works.insert(id.clone(), Work::new(project));
        (state, id)
    }

    fn named(id: &WorkId, name: &str) -> Reference {
        Reference { work: id.clone(), name: name.parse().unwrap() }
    }

    #[test]
    fn a_work_keeps_so_many_documents_and_rewrites_any_of_them() {
        let (mut state, id) = with_a_work();
        for at in 0..MOST_PER_WORK {
            write(&mut state, &Actor::Outside, named(&id, &format!("{at}.log"))).unwrap();
        }
        assert!(write(&mut state, &Actor::Outside, named(&id, "more.log")).is_err());
        assert!(write(&mut state, &Actor::Outside, named(&id, "0.log")).is_ok());
        delete(&mut state, &Actor::Outside, &named(&id, "0.log")).unwrap();
        assert!(delete(&mut state, &Actor::Outside, &named(&id, "0.log")).is_err(), "nothing to delete");
        assert!(write(&mut state, &Actor::Outside, named(&id, "more.log")).is_ok());
    }

    #[test]
    fn documents_are_written_as_the_brief_is() {
        let (mut state, id) = with_a_work();
        assert!(check_writer(&state, &Actor::Outside, &id).is_ok());

        workspace::begin(&mut state, "g".into(), Workspace::Work(id.clone()), "claude".parse().unwrap(), "s".into()).unwrap();
        workspace::run(&mut state, &"g".into(), "s1".into()).unwrap();
        assert!(check_writer(&state, &Actor::Outside, &id).is_err(), "its agent runs");
        assert!(check_writer(&state, &Actor::Inside("s1".into()), &id).is_ok());

        workspace::stop(&mut state, &"g".into()).unwrap();
        state.works.get_mut(&id).unwrap().status = Status::Done;
        assert!(check_writer(&state, &Actor::Outside, &id).is_err(), "finished");
        assert!(check_writer(&state, &Actor::Outside, &WorkId::new()).is_err(), "no such Work");
    }
}
