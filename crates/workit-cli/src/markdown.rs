//! A ticket as text: YAML frontmatter, a `# title` line, then the body. It
//! is what `show` prints and `apply` reads. People name a ticket's project
//! by its current name, and leave its revision as it was read, so `apply`
//! can tell whether the Work changed since.

use std::collections::BTreeSet;

use jiff::civil::Date;
use workit_core::{ProjectName, Relation, State, Status, Work};
use workit_server::store::Text;
use serde::{Deserialize, Serialize};

const FENCE: &str = "---\n";
const TITLE: &str = "# ";

#[derive(Serialize, Deserialize)]
struct Frontmatter {
    revision: u32,
    status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project: Option<ProjectName>,
    created: Date,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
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

pub fn parse(text: &str, state: &State) -> Result<(u32, Work, Text), String> {
    let (yaml, rest) = text
        .strip_prefix(FENCE)
        .and_then(|after| after.split_once(&format!("\n{FENCE}")))
        .ok_or("missing frontmatter")?;
    let frontmatter: Frontmatter = serde_saphyr::from_str(yaml).map_err(|e| e.to_string())?;
    let (title, body) = rest
        .trim_start_matches('\n')
        .strip_prefix(TITLE)
        .map(|after| after.split_once('\n').unwrap_or((after, "")))
        .ok_or("body must start with a `# title` line")?;
    let project = frontmatter
        .project
        .map(|name| state.project_named(&name).ok_or(format!("no project named {name}")))
        .transpose()?;
    let work = Work { status: frontmatter.status, project, relations: frontmatter.relations };
    let body = body.strip_prefix('\n').unwrap_or(body);
    Ok((frontmatter.revision, work, Text { title: title.to_owned(), created: frontmatter.created, body: body.to_owned() }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use workit_core::{Project, WorkId};

    fn state() -> State {
        let flashinfer = Project { name: "flashinfer-ai/flashinfer".parse().unwrap(), url: "url".into() };
        State { projects: [("f1a5h0".parse().unwrap(), flashinfer)].into(), ..State::default() }
    }

    fn sample() -> (u32, Work, Text) {
        let work = Work { status: Status::InProgress, project: Some("f1a5h0".into()), ..Work::default() };
        let title = "fix: \"quoted\" title".into();
        (3, work, Text { title, created: jiff::civil::date(2026, 12, 1), body: "# Notes\n\nfirst line\n".into() })
    }

    fn render(ticket: &(u32, Work, Text), state: &State) -> String {
        super::render(ticket.0, &ticket.1, &ticket.2, state)
    }

    #[test]
    fn title_is_the_first_heading_and_frontmatter_needs_no_quotes() {
        assert_eq!(
            render(&sample(), &state()),
            "---\nrevision: 3\nstatus: in-progress\nproject: flashinfer-ai/flashinfer\ncreated: 2026-12-01\n---\n\n\
             # fix: \"quoted\" title\n\n# Notes\n\nfirst line\n",
        );
    }

    #[test]
    fn relations_are_a_list_of_kind_and_id_and_read_back() {
        let mut ticket = sample();
        let blocker: WorkId = "m0jk70".parse().unwrap();
        let origin: WorkId = "k3x9p2".parse().unwrap();
        ticket.1.relations = BTreeSet::from([Relation::DerivesFrom(origin), Relation::BlockedBy(blocker)]);
        let text = render(&ticket, &state());
        assert_eq!(
            text,
            "---\nrevision: 3\nstatus: in-progress\nproject: flashinfer-ai/flashinfer\ncreated: 2026-12-01\nrelations:\n\
             - blocked-by: m0jk70\n- derives-from: k3x9p2\n---\n\n\
             # fix: \"quoted\" title\n\n# Notes\n\nfirst line\n",
        );
        assert_eq!(parse(&text, &state()).unwrap(), ticket);
    }

    #[test]
    fn ticket_without_a_project_omits_the_field() {
        let mut ticket = sample();
        ticket.1.project = None;
        let text = render(&ticket, &state());
        assert!(!text.contains("project:"));
        assert_eq!(parse(&text, &state()).unwrap(), ticket);
    }

    #[test]
    fn text_without_frontmatter_or_title_heading_is_refused() {
        let text = render(&sample(), &state());
        assert!(parse("just text", &state()).is_err());
        assert!(parse(&text.replace("# fix", "fix"), &state()).is_err());
    }
}
