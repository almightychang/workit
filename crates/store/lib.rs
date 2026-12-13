use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use domain::{Project, Relation, Status, Ticket, WorkId};

const ROOT: &str = ".backlog";
const WORK_FILE: &str = "work.md";
const FENCE: &str = "---\n";
const TITLE: &str = "# ";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("{path}: {reason}")]
    Invalid { path: PathBuf, reason: String },
}

#[derive(Debug, Default)]
pub struct Backlog {
    pub tickets: BTreeMap<WorkId, Ticket>,
    pub broken: Vec<BrokenFile>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BrokenFile {
    pub id: WorkId,
    pub reason: String,
}

pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn locate(start: &Path) -> Store {
        let root = start
            .ancestors()
            .map(|dir| dir.join(ROOT))
            .find(|root| root.is_dir())
            .unwrap_or_else(|| start.join(ROOT));
        Store { root }
    }

    pub fn work_file(&self, id: WorkId) -> PathBuf {
        self.work_dir(id).join(WORK_FILE)
    }

    fn work_dir(&self, id: WorkId) -> PathBuf {
        self.root.join(id.to_string())
    }

    pub fn create(&self, id: WorkId, ticket: &Ticket) -> Result<PathBuf, Error> {
        let path = self.work_file(id);
        let text = render(ticket).map_err(|reason| Error::Invalid { path: path.clone(), reason })?;
        fs::create_dir_all(&self.root)?;
        fs::create_dir(self.work_dir(id))?;
        fs::write(&path, text)?;
        Ok(path)
    }

    pub fn load(&self) -> io::Result<Backlog> {
        let mut backlog = Backlog::default();
        for id in self.work_ids()? {
            match read(&self.work_file(id)) {
                Ok(ticket) => {
                    backlog.tickets.insert(id, ticket);
                }
                Err(reason) => backlog.broken.push(BrokenFile { id, reason }),
            }
        }
        Ok(backlog)
    }

    fn work_ids(&self) -> io::Result<Vec<WorkId>> {
        let entries = match fs::read_dir(&self.root) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            entries => entries?,
        };
        let mut found = Vec::new();
        for entry in entries {
            let entry = entry?;
            let id = entry.file_name().to_str().and_then(|name| name.parse().ok());
            if let Some(id) = id
                && entry.file_type()?.is_dir()
            {
                found.push(id);
            }
        }
        Ok(found)
    }
}

#[derive(Serialize, Deserialize)]
struct Frontmatter {
    status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project: Option<Project>,
    created: Date,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    relations: Vec<Relation>,
}

fn render(ticket: &Ticket) -> Result<String, String> {
    if ticket.title.contains('\n') {
        return Err("title spans more than one line".into());
    }
    let frontmatter = Frontmatter {
        status: ticket.status,
        project: ticket.project.clone(),
        created: ticket.created,
        relations: ticket.relations.clone(),
    };
    let options = serde_saphyr::ser_options! { yaml_12: true, no_lang_directive: true };
    let yaml =
        serde_saphyr::to_string_with_options(&frontmatter, options).map_err(|e| e.to_string())?;
    Ok(format!("{FENCE}{yaml}{FENCE}\n{TITLE}{}\n\n{}", ticket.title, ticket.body))
}

fn read(path: &Path) -> Result<Ticket, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    parse(&text)
}

fn parse(text: &str) -> Result<Ticket, String> {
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
    Ok(Ticket {
        project: frontmatter.project,
        title: title.to_owned(),
        status: frontmatter.status,
        created: frontmatter.created,
        relations: frontmatter.relations,
        body: body.strip_prefix('\n').unwrap_or(body).to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Ticket {
        let mut ticket = Ticket::new(project("flashinfer"), "fix: \"quoted\" title".into(), day(1));
        ticket.status = Status::InProgress;
        ticket.body = "# Notes\n\nfirst line\n".into();
        ticket
    }

    fn project(name: &str) -> Option<Project> {
        Some(name.parse().unwrap())
    }

    fn day(d: i8) -> Date {
        jiff::civil::date(2026, 12, d)
    }

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::locate(dir.path());
        (dir, store)
    }

    fn only(store: &Store) -> Ticket {
        let mut tickets = store.load().unwrap().tickets;
        assert_eq!(tickets.len(), 1);
        tickets.pop_first().unwrap().1
    }

    fn create(store: &Store, ticket: &Ticket) -> PathBuf {
        store.create(WorkId::new(), ticket).unwrap()
    }

    #[test]
    fn created_ticket_lists_back_unchanged() {
        let (_dir, store) = store();
        let ticket = sample();
        create(&store, &ticket);
        assert_eq!(only(&store), ticket);
    }

    #[test]
    fn title_is_the_first_heading_and_frontmatter_needs_no_quotes() {
        let (_dir, store) = store();
        let path = create(&store, &sample());
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "---\nstatus: in-progress\nproject: flashinfer\ncreated: 2026-12-01\n---\n\n\
             # fix: \"quoted\" title\n\n# Notes\n\nfirst line\n",
        );
    }

    #[test]
    fn relations_are_written_as_a_list_of_kind_and_id() {
        let (_dir, store) = store();
        let mut ticket = sample();
        let blocker: WorkId = "m0jk70".parse().unwrap();
        let origin: WorkId = "k3x9p2".parse().unwrap();
        ticket.relations = vec![Relation::BlockedBy(blocker), Relation::DerivedFrom(origin)];
        let path = create(&store, &ticket);
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "---\nstatus: in-progress\nproject: flashinfer\ncreated: 2026-12-01\nrelations:\n\
             - blocked-by: m0jk70\n- derived-from: k3x9p2\n---\n\n\
             # fix: \"quoted\" title\n\n# Notes\n\nfirst line\n",
        );
        assert_eq!(only(&store), ticket);
    }

    #[test]
    fn locate_finds_the_backlog_of_an_enclosing_directory() {
        let (dir, store) = store();
        create(&store, &sample());
        let nested = dir.path().join("src/deep");
        fs::create_dir_all(&nested).unwrap();
        assert_eq!(Store::locate(&nested).load().unwrap().tickets.len(), 1);
    }

    #[test]
    fn creating_an_existing_id_fails_without_overwriting() {
        let (_dir, store) = store();
        let id = WorkId::new();
        let ticket = sample();
        store.create(id, &ticket).unwrap();
        let mut clash = ticket.clone();
        clash.title = "other".into();
        assert!(store.create(id, &clash).is_err());
        assert_eq!(only(&store).title, ticket.title);
    }

    #[test]
    fn list_skips_entries_that_are_not_work_folders() {
        let (_dir, store) = store();
        create(&store, &sample());
        fs::write(store.root.join(".DS_Store"), "").unwrap();
        fs::create_dir(store.root.join(".git")).unwrap();
        fs::write(store.root.join("README.md"), "").unwrap();
        fs::create_dir(store.root.join("projects")).unwrap();
        only(&store);
    }

    #[test]
    fn every_work_folder_sits_directly_under_the_root() {
        let (dir, store) = store();
        let id = WorkId::new();
        let path = store.create(id, &sample()).unwrap();
        assert_eq!(path, dir.path().join(format!(".backlog/{id}/work.md")));
    }

    #[test]
    fn ticket_without_a_project_omits_the_field() {
        let (_dir, store) = store();
        let mut ticket = sample();
        ticket.project = None;
        let path = create(&store, &ticket);
        assert!(!fs::read_to_string(path).unwrap().contains("project:"));
        assert_eq!(only(&store), ticket);
    }

    #[test]
    fn list_of_a_missing_root_is_empty() {
        let (_dir, store) = store();
        assert!(store.load().unwrap().tickets.is_empty());
    }

    #[test]
    fn multi_line_title_is_refused_before_creating_the_folder() {
        let (_dir, store) = store();
        let mut ticket = sample();
        ticket.title = "one\ntwo".into();
        assert!(matches!(store.create(WorkId::new(), &ticket), Err(Error::Invalid { .. })));
        assert!(store.load().unwrap().tickets.is_empty());
    }

    fn backlog_with_one_file_rewritten(edit: impl Fn(String) -> String) -> (Backlog, WorkId) {
        let (_dir, store) = store();
        let (healthy, broken) = (WorkId::new(), WorkId::new());
        store.create(healthy, &sample()).unwrap();
        let path = store.create(broken, &sample()).unwrap();
        fs::write(&path, edit(fs::read_to_string(&path).unwrap())).unwrap();
        let backlog = store.load().unwrap();
        assert_eq!(backlog.tickets, BTreeMap::from([(healthy, sample())]));
        (backlog, broken)
    }

    #[test]
    fn body_without_a_title_heading_is_reported_while_the_rest_list() {
        let (backlog, broken) = backlog_with_one_file_rewritten(|text| text.replace("# fix", "fix"));
        assert!(matches!(backlog.broken[..], [BrokenFile { id, .. }] if id == broken));
    }

    #[test]
    fn file_without_frontmatter_is_reported_while_the_rest_list() {
        let (backlog, broken) = backlog_with_one_file_rewritten(|_| "just text".into());
        assert!(matches!(backlog.broken[..], [BrokenFile { id, .. }] if id == broken));
    }
}
