//! A ticket as `show` prints it: YAML frontmatter, a `# title` line, then
//! the body. Its project is named by its current name, and the current
//! revision also names the sandboxes open in the Work and the threads it
//! watches.

use std::collections::BTreeSet;

use jiff::civil::Date;
use workit_core::watch::State as ThreadState;
use workit_core::{Agent, ProjectName, Relation, State, Status, Work, WorkId};
use workit_server::store::Text;
use serde::Serialize;

const FENCE: &str = "---\n";
const TITLE: &str = "# ";

#[derive(Serialize)]
struct Frontmatter {
    revision: u32,
    status: Status,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<ProjectName>,
    created: Date,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    relations: BTreeSet<Relation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sandboxes: Option<Sandboxes>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    threads: Vec<Thread>,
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

/// What is open in a Work and what it watches, as of now.
pub struct Now {
    pub sandboxes: Option<Sandboxes>,
    pub threads: Vec<Thread>,
}

impl Now {
    pub fn of(state: &State, id: &WorkId) -> Now {
        Now { sandboxes: Sandboxes::of(state, id), threads: Thread::of(state, id) }
    }
}

/// The ticket at the revision, and what is open in it and what it watches
/// if that is given.
pub fn render(revision: u32, work: &Work, text: &Text, state: &State, now: Option<Now>) -> String {
    let Now { sandboxes, threads } = now.unwrap_or(Now { sandboxes: None, threads: Vec::new() });
    let frontmatter = Frontmatter {
        revision,
        status: work.status,
        project: work.project.as_ref().map(|id| state.projects[id].name.clone()),
        created: text.created,
        relations: work.relations.clone(),
        sandboxes,
        threads,
    };
    let options = serde_saphyr::ser_options! { yaml_12: true, no_lang_directive: true };
    let yaml = serde_saphyr::to_string_with_options(&frontmatter, options).expect("frontmatter is plain data");
    format!("{FENCE}{yaml}{FENCE}\n{TITLE}{}\n\n{}", text.title, text.body)
}
