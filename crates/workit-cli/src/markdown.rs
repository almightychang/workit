//! A ticket as `show` prints it: YAML frontmatter, a `# title` line, then
//! the body. Its project is named by its current name.

use std::collections::BTreeSet;

use jiff::civil::Date;
use workit_core::{ProjectName, Relation, State, Status, Work};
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
}

pub fn render(revision: u32, work: &Work, text: &Text, state: &State) -> String {
    let frontmatter = Frontmatter {
        revision,
        status: work.status,
        project: work.project.as_ref().map(|id| state.projects[id].name.clone()),
        created: text.created,
        relations: work.relations.clone(),
    };
    let options = serde_saphyr::ser_options! { yaml_12: true, no_lang_directive: true };
    let yaml = serde_saphyr::to_string_with_options(&frontmatter, options).expect("frontmatter is plain data");
    format!("{FENCE}{yaml}{FENCE}\n{TITLE}{}\n\n{}", text.title, text.body)
}
