//! A Work as `show` prints it: YAML frontmatter, a `# title` line, then
//! its brief. Its project is named by its current name, and the current
//! revision also names the sandboxes open in the Work, the threads it
//! watches and its documents.

use std::collections::BTreeSet;

use jiff::civil::Date;
use workit_core::watch::State as ThreadState;
use workit_core::{Agent, ProjectName, Relation, State, Status, Work, WorkId};
use workit_server::store::{Document, Text};
use serde::Serialize;

const FENCE: &str = "---\n";
const TITLE: &str = "# ";

#[derive(Serialize)]
struct Frontmatter {
    revision: u32,
    status: Status,
    project: ProjectName,
    created: Date,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    relations: BTreeSet<Relation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sandboxes: Option<Sandboxes>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    threads: Vec<Thread>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    documents: Vec<String>,
}

/// An issue or a pull request the Work watches, as workit last saw it; CI
/// is read only while it is open.
#[derive(Serialize)]
pub struct Thread {
    url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    checks: Option<String>,
}

impl Thread {
    pub fn of(state: &State, id: &WorkId) -> Vec<Thread> {
        let watched = state.links.iter().filter(|(work, _)| work == id).map(|(_, url)| url);
        watched
            .map(|url| {
                let seen = state.snapshots.get(url);
                Thread {
                    url: url.to_string(),
                    state: seen.map(|seen| seen.state.to_string()),
                    checks: seen.filter(|seen| seen.state == ThreadState::Open).and_then(|seen| seen.checks).map(|checks| checks.to_string()),
                }
            })
            .collect()
    }
}

/// The sandboxes open in a Work now: its agent's and a person's shells.
#[derive(Serialize)]
pub struct Sandboxes {
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    shells: Vec<String>,
}

impl Sandboxes {
    /// None while nothing is open in the Work.
    pub fn of(state: &State, id: &WorkId) -> Option<Sandboxes> {
        let agent = state.running.get(&Agent::Work(id.clone())).map(ToString::to_string);
        let shells: Vec<String> = state.shells_of(id).map(ToString::to_string).collect();
        (agent.is_some() || !shells.is_empty()).then_some(Sandboxes { agent, shells })
    }
}

/// What is open in a Work, what it watches and the names of its documents,
/// as of now.
#[derive(Default)]
pub struct Now {
    pub sandboxes: Option<Sandboxes>,
    pub threads: Vec<Thread>,
    pub documents: Vec<String>,
}

impl Now {
    pub fn of(state: &State, id: &WorkId, documents: &[Document]) -> Now {
        let documents = documents.iter().map(|document| document.name.to_string()).collect();
        Now { sandboxes: Sandboxes::of(state, id), threads: Thread::of(state, id), documents }
    }
}

/// The Work at the revision, and what is open in it, what it watches and
/// its documents if that is given.
pub fn render(revision: u32, work: &Work, text: &Text, state: &State, now: Option<Now>) -> String {
    let Now { sandboxes, threads, documents } = now.unwrap_or_default();
    let frontmatter = Frontmatter {
        revision,
        status: work.status,
        project: state.projects[&work.project].name.clone(),
        created: text.created,
        relations: work.relations.clone(),
        sandboxes,
        threads,
        documents,
    };
    let options = serde_saphyr::ser_options! { yaml_12: true, no_lang_directive: true };
    let yaml = serde_saphyr::to_string_with_options(&frontmatter, options).expect("frontmatter is plain data");
    format!("{FENCE}{yaml}{FENCE}\n{TITLE}{}\n\n{}", text.title, text.body)
}
