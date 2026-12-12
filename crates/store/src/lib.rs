use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use domain::{Backlog, BrokenTask, Project, Relation, Status, Task, TaskId};

const ROOT: &str = ".backlog";
const TASK_FILE: &str = "task.md";
const FENCE: &str = "---\n";
const TITLE: &str = "# ";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("{path}: {reason}")]
    Invalid { path: PathBuf, reason: String },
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

    pub fn task_file(&self, id: TaskId) -> PathBuf {
        self.task_dir(id).join(TASK_FILE)
    }

    fn task_dir(&self, id: TaskId) -> PathBuf {
        self.root.join(id.to_string())
    }

    pub fn create(&self, task: &Task) -> Result<PathBuf, Error> {
        let path = self.task_file(task.id);
        let text = render(task).map_err(|reason| Error::Invalid { path: path.clone(), reason })?;
        fs::create_dir_all(&self.root)?;
        fs::create_dir(self.task_dir(task.id))?;
        fs::write(&path, text)?;
        Ok(path)
    }

    pub fn load(&self) -> io::Result<Backlog> {
        let mut backlog = Backlog::default();
        for id in self.task_ids()? {
            match read(id, &self.task_file(id)) {
                Ok(task) => backlog.tasks.push(task),
                Err(reason) => backlog.broken.push(BrokenTask { id, reason }),
            }
        }
        Ok(backlog)
    }

    fn task_ids(&self) -> io::Result<Vec<TaskId>> {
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

fn render(task: &Task) -> Result<String, String> {
    if task.title.contains('\n') {
        return Err("title spans more than one line".into());
    }
    let frontmatter = Frontmatter {
        status: task.status,
        project: task.project.clone(),
        created: task.created,
        relations: task.relations.clone(),
    };
    let options = serde_saphyr::ser_options! { yaml_12: true, no_lang_directive: true };
    let yaml =
        serde_saphyr::to_string_with_options(&frontmatter, options).map_err(|e| e.to_string())?;
    Ok(format!("{FENCE}{yaml}{FENCE}\n{TITLE}{}\n\n{}", task.title, task.body))
}

fn read(id: TaskId, path: &Path) -> Result<Task, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    parse(id, &text)
}

fn parse(id: TaskId, text: &str) -> Result<Task, String> {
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
    Ok(Task {
        id,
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

    fn sample() -> Task {
        let mut task = Task::new(TaskId::new(), project("flashinfer"), "fix: \"quoted\" title".into(), day(1));
        task.status = Status::InProgress;
        task.body = "# Notes\n\nfirst line\n".into();
        task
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

    fn only(store: &Store) -> Task {
        let mut tasks = store.load().unwrap().tasks;
        assert_eq!(tasks.len(), 1);
        tasks.remove(0)
    }

    #[test]
    fn created_task_lists_back_unchanged() {
        let (_dir, store) = store();
        let task = sample();
        store.create(&task).unwrap();
        assert_eq!(only(&store), task);
    }

    #[test]
    fn title_is_the_first_heading_and_frontmatter_needs_no_quotes() {
        let (_dir, store) = store();
        let path = store.create(&sample()).unwrap();
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "---\nstatus: in-progress\nproject: flashinfer\ncreated: 2026-12-01\n---\n\n\
             # fix: \"quoted\" title\n\n# Notes\n\nfirst line\n",
        );
    }

    #[test]
    fn relations_are_written_as_a_list_of_kind_and_id() {
        let (_dir, store) = store();
        let mut task = sample();
        let blocker: TaskId = "m0jk70".parse().unwrap();
        let origin: TaskId = "k3x9p2".parse().unwrap();
        task.relations = vec![Relation::BlockedBy(blocker), Relation::DerivedFrom(origin)];
        let path = store.create(&task).unwrap();
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "---\nstatus: in-progress\nproject: flashinfer\ncreated: 2026-12-01\nrelations:\n\
             - blocked-by: m0jk70\n- derived-from: k3x9p2\n---\n\n\
             # fix: \"quoted\" title\n\n# Notes\n\nfirst line\n",
        );
        assert_eq!(only(&store), task);
    }

    #[test]
    fn locate_finds_the_backlog_of_an_enclosing_directory() {
        let (dir, store) = store();
        store.create(&sample()).unwrap();
        let nested = dir.path().join("src/deep");
        fs::create_dir_all(&nested).unwrap();
        assert_eq!(Store::locate(&nested).load().unwrap().tasks.len(), 1);
    }

    #[test]
    fn creating_an_existing_id_fails_without_overwriting() {
        let (_dir, store) = store();
        let task = sample();
        store.create(&task).unwrap();
        let mut clash = task.clone();
        clash.title = "other".into();
        assert!(store.create(&clash).is_err());
        assert_eq!(only(&store).title, task.title);
    }

    #[test]
    fn list_skips_entries_that_are_not_task_folders() {
        let (_dir, store) = store();
        store.create(&sample()).unwrap();
        fs::write(store.root.join(".DS_Store"), "").unwrap();
        fs::create_dir(store.root.join(".git")).unwrap();
        fs::write(store.root.join("README.md"), "").unwrap();
        fs::create_dir(store.root.join("projects")).unwrap();
        only(&store);
    }

    #[test]
    fn every_task_folder_sits_directly_under_the_root() {
        let (dir, store) = store();
        let task = sample();
        let path = store.create(&task).unwrap();
        assert_eq!(path, dir.path().join(format!(".backlog/{}/task.md", task.id)));
    }

    #[test]
    fn task_without_a_project_omits_the_field() {
        let (_dir, store) = store();
        let mut task = sample();
        task.project = None;
        let path = store.create(&task).unwrap();
        assert!(!fs::read_to_string(path).unwrap().contains("project:"));
        assert_eq!(only(&store), task);
    }

    #[test]
    fn list_of_a_missing_root_is_empty() {
        let (_dir, store) = store();
        assert!(store.load().unwrap().tasks.is_empty());
    }

    #[test]
    fn multi_line_title_is_refused_before_creating_the_folder() {
        let (_dir, store) = store();
        let mut task = sample();
        task.title = "one\ntwo".into();
        assert!(matches!(store.create(&task), Err(Error::Invalid { .. })));
        assert!(store.load().unwrap().tasks.is_empty());
    }

    fn backlog_with_one_file_rewritten(edit: impl Fn(String) -> String) -> (Backlog, TaskId) {
        let (_dir, store) = store();
        let healthy = sample();
        let mut broken = sample();
        broken.id = TaskId::new();
        store.create(&healthy).unwrap();
        let path = store.create(&broken).unwrap();
        fs::write(&path, edit(fs::read_to_string(&path).unwrap())).unwrap();
        let backlog = store.load().unwrap();
        assert_eq!(backlog.tasks, [healthy]);
        (backlog, broken.id)
    }

    #[test]
    fn body_without_a_title_heading_is_reported_while_the_rest_list() {
        let (backlog, broken) = backlog_with_one_file_rewritten(|text| text.replace("# fix", "fix"));
        assert!(matches!(backlog.broken[..], [BrokenTask { id, .. }] if id == broken));
    }

    #[test]
    fn file_without_frontmatter_is_reported_while_the_rest_list() {
        let (backlog, broken) = backlog_with_one_file_rewritten(|_| "just text".into());
        assert!(matches!(backlog.broken[..], [BrokenTask { id, .. }] if id == broken));
    }
}
