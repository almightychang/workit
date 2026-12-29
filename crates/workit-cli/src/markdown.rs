//! A Work as `show` prints it: YAML frontmatter, a `# title` line, then
//! its brief. The current revision also names the sandboxes open in the
//! Work, the threads it watches and its documents.

use serde::Serialize;
use workit_core::{Relation, Status, WorkId};
use workit_protocol::{self as protocol, Now, ThreadState, Work};

const FENCE: &str = "---\n";
const TITLE: &str = "# ";

#[derive(Serialize)]
struct Frontmatter<'a> {
    revision: u32,
    status: Status,
    project: &'a str,
    created: &'a str,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    relations: Vec<Relation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sandboxes: Option<Sandboxes<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    threads: Vec<Thread<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    documents: Vec<&'a str>,
}

/// The sandboxes open in a Work now: its agent's and a person's shells.
#[derive(Serialize)]
struct Sandboxes<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<&'a str>,
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    shells: &'a [String],
}

impl Sandboxes<'_> {
    /// None while nothing is open in the Work.
    fn of(now: &Now) -> Option<Sandboxes<'_>> {
        (now.agent.is_some() || !now.shells.is_empty()).then_some(Sandboxes { agent: now.agent.as_deref(), shells: &now.shells })
    }
}

/// An issue or a pull request the Work watches, as workit last saw it; its
/// CI matters only while it is open.
#[derive(Serialize)]
struct Thread<'a> {
    url: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    checks: Option<String>,
}

impl Thread<'_> {
    fn of(thread: &protocol::Thread) -> Thread<'_> {
        let checks = thread.checks.filter(|_| thread.state == Some(ThreadState::Open));
        Thread { url: &thread.url, state: thread.state.map(|state| state.to_string()), checks: checks.map(|checks| checks.to_string()) }
    }
}

pub fn render(work: &Work) -> String {
    let relations = |ids: &[String], relation: fn(WorkId) -> Relation| ids.iter().map(|id| relation(id.as_str().into())).collect::<Vec<_>>();
    let now = work.now.as_ref();
    let frontmatter = Frontmatter {
        revision: work.revision,
        status: work.status,
        project: &work.project,
        created: &work.created,
        relations: [relations(&work.blocked_by, Relation::BlockedBy), relations(&work.derives_from, Relation::DerivesFrom)].concat(),
        sandboxes: now.and_then(Sandboxes::of),
        threads: now.map_or(Vec::new(), |now| now.threads.iter().map(Thread::of).collect()),
        documents: now.map_or(Vec::new(), |now| now.documents.iter().map(|document| document.name.as_str()).collect()),
    };
    let options = serde_saphyr::ser_options! { yaml_12: true, no_lang_directive: true };
    let yaml = serde_saphyr::to_string_with_options(&frontmatter, options).expect("frontmatter is plain data");
    format!("{FENCE}{yaml}{FENCE}\n{TITLE}{}\n\n{}", work.title, work.body)
}
