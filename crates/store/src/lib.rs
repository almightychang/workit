use std::fs;
use std::io;
use std::path::PathBuf;

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use domain::{Status, Task, TaskId};

const TASK_FILE: &str = "task.md";
const FENCE: &str = "---\n";
const TITLE: &str = "# ";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("{path}: {reason}")]
    Format { path: PathBuf, reason: String },
}

pub struct Store {
    root: PathBuf,
}

impl Store {
    pub fn new(root: impl Into<PathBuf>) -> Store {
        Store { root: root.into() }
    }

    pub fn create(&self, task: &Task) -> Result<(), Error> {
        let (path, text) = self.rendered(task)?;
        fs::create_dir_all(&self.root)?;
        fs::create_dir(self.dir(task.id))?;
        Ok(fs::write(path, text)?)
    }

    pub fn load(&self, id: TaskId) -> Result<Task, Error> {
        let path = self.dir(id).join(TASK_FILE);
        let text = fs::read_to_string(&path)?;
        parse(id, &text).map_err(|reason| Error::Format { path, reason })
    }

    pub fn save(&self, task: &Task) -> Result<(), Error> {
        let (path, text) = self.rendered(task)?;
        Ok(fs::write(path, text)?)
    }

    pub fn list(&self) -> Result<Vec<Task>, Error> {
        let entries = match fs::read_dir(&self.root) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            entries => entries?,
        };
        let mut tasks = Vec::new();
        for entry in entries {
            let entry = entry?;
            let id = entry.file_name().to_str().and_then(|name| name.parse().ok());
            if let Some(id) = id
                && entry.file_type()?.is_dir()
            {
                tasks.push(self.load(id)?);
            }
        }
        Ok(tasks)
    }

    pub fn delete(&self, id: TaskId) -> Result<(), Error> {
        Ok(fs::remove_dir_all(self.dir(id))?)
    }

    fn rendered(&self, task: &Task) -> Result<(PathBuf, String), Error> {
        let path = self.dir(task.id).join(TASK_FILE);
        match render(task) {
            Ok(text) => Ok((path, text)),
            Err(reason) => Err(Error::Format { path, reason }),
        }
    }

    fn dir(&self, id: TaskId) -> PathBuf {
        self.root.join(id.to_string())
    }
}

#[derive(Serialize, Deserialize)]
struct Frontmatter {
    status: Status,
    created: Date,
    updated: Date,
}

fn render(task: &Task) -> Result<String, String> {
    if task.title.contains('\n') {
        return Err("title spans more than one line".into());
    }
    let frontmatter = Frontmatter {
        status: task.status,
        created: task.created,
        updated: task.updated,
    };
    let options = serde_saphyr::ser_options! { yaml_12: true, no_lang_directive: true };
    let yaml =
        serde_saphyr::to_string_with_options(&frontmatter, options).map_err(|e| e.to_string())?;
    Ok(format!("{FENCE}{yaml}{FENCE}\n{TITLE}{}\n\n{}", task.title, task.body))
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
        title: title.to_owned(),
        status: frontmatter.status,
        created: frontmatter.created,
        updated: frontmatter.updated,
        body: body.strip_prefix('\n').unwrap_or(body).to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Task {
        let mut task = Task::new(TaskId::new(), "fix: \"quoted\" title".into(), day(1));
        task.move_to(Status::InProgress, day(2));
        task.body = "# Notes\n\nfirst line\n".into();
        task
    }

    fn day(d: i8) -> Date {
        jiff::civil::date(2026, 12, d)
    }

    fn store() -> (tempfile::TempDir, Store) {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join(".backlog"));
        (dir, store)
    }

    fn read(store: &Store, task: &Task) -> String {
        fs::read_to_string(store.dir(task.id).join(TASK_FILE)).unwrap()
    }

    #[test]
    fn created_task_loads_back_unchanged() {
        let (_dir, store) = store();
        let task = sample();
        store.create(&task).unwrap();
        let loaded = store.load(task.id).unwrap();
        assert_eq!(
            (loaded.title, loaded.status, loaded.created, loaded.updated, loaded.body),
            (task.title, task.status, task.created, task.updated, task.body),
        );
    }

    #[test]
    fn creating_an_existing_id_fails_without_overwriting() {
        let (_dir, store) = store();
        let task = sample();
        store.create(&task).unwrap();
        let mut clash = task.clone();
        clash.title = "other".into();
        assert!(store.create(&clash).is_err());
        assert_eq!(store.load(task.id).unwrap().title, task.title);
    }

    #[test]
    fn list_skips_entries_that_are_not_task_folders() {
        let (_dir, store) = store();
        let task = sample();
        store.create(&task).unwrap();
        fs::write(store.root.join(".DS_Store"), "").unwrap();
        fs::create_dir(store.root.join("notes")).unwrap();
        let ids: Vec<_> = store.list().unwrap().into_iter().map(|t| t.id).collect();
        assert_eq!(ids, [task.id]);
    }

    #[test]
    fn list_of_a_missing_root_is_empty() {
        let (_dir, store) = store();
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn delete_removes_attachments_too() {
        let (_dir, store) = store();
        let task = sample();
        store.create(&task).unwrap();
        fs::write(store.dir(task.id).join("run.log"), "log").unwrap();
        store.delete(task.id).unwrap();
        assert!(!store.dir(task.id).exists());
    }

    #[test]
    fn title_is_the_first_heading_and_frontmatter_needs_no_quotes() {
        let (_dir, store) = store();
        let task = sample();
        store.create(&task).unwrap();
        assert_eq!(
            read(&store, &task),
            "---\nstatus: in-progress\ncreated: 2026-12-01\nupdated: 2026-12-02\n---\n\n\
             # fix: \"quoted\" title\n\n# Notes\n\nfirst line\n",
        );
    }

    #[test]
    fn body_without_a_title_heading_is_a_format_error() {
        let (_dir, store) = store();
        let task = sample();
        store.create(&task).unwrap();
        let path = store.dir(task.id).join(TASK_FILE);
        let text = read(&store, &task).replace("# fix", "fix");
        fs::write(path, text).unwrap();
        assert!(matches!(store.load(task.id), Err(Error::Format { .. })));
    }

    #[test]
    fn multi_line_title_is_refused_before_creating_the_folder() {
        let (_dir, store) = store();
        let mut task = sample();
        task.title = "one\ntwo".into();
        assert!(matches!(store.create(&task), Err(Error::Format { .. })));
        assert!(!store.dir(task.id).exists());
    }

    #[test]
    fn file_without_frontmatter_is_a_format_error() {
        let (_dir, store) = store();
        let task = sample();
        store.create(&task).unwrap();
        fs::write(store.dir(task.id).join(TASK_FILE), "just text").unwrap();
        assert!(matches!(store.load(task.id), Err(Error::Format { .. })));
    }
}
