use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use domain::{Status, Task, TaskId};

const ROOT: &str = ".backlog";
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
    pub fn locate(start: &Path) -> Store {
        let root = start
            .ancestors()
            .map(|dir| dir.join(ROOT))
            .find(|root| root.is_dir())
            .unwrap_or_else(|| start.join(ROOT));
        Store { root }
    }

    pub fn create(&self, task: &Task) -> Result<PathBuf, Error> {
        let path = self.file(task.id);
        let text = render(task).map_err(|reason| Error::Format { path: path.clone(), reason })?;
        fs::create_dir_all(&self.root)?;
        fs::create_dir(self.root.join(task.id.to_string()))?;
        fs::write(&path, text)?;
        Ok(path)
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

    fn load(&self, id: TaskId) -> Result<Task, Error> {
        let path = self.file(id);
        let text = fs::read_to_string(&path)?;
        parse(id, &text).map_err(|reason| Error::Format { path, reason })
    }

    fn file(&self, id: TaskId) -> PathBuf {
        self.root.join(id.to_string()).join(TASK_FILE)
    }
}

#[derive(Serialize, Deserialize)]
struct Frontmatter {
    status: Status,
    created: Date,
}

fn render(task: &Task) -> Result<String, String> {
    if task.title.contains('\n') {
        return Err("title spans more than one line".into());
    }
    let frontmatter = Frontmatter {
        status: task.status,
        created: task.created,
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
        body: body.strip_prefix('\n').unwrap_or(body).to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Task {
        let mut task = Task::new(TaskId::new(), "fix: \"quoted\" title".into(), day(1));
        task.status = Status::InProgress;
        task.body = "# Notes\n\nfirst line\n".into();
        task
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
        let mut tasks = store.list().unwrap();
        assert_eq!(tasks.len(), 1);
        tasks.remove(0)
    }

    #[test]
    fn created_task_lists_back_unchanged() {
        let (_dir, store) = store();
        let task = sample();
        store.create(&task).unwrap();
        let listed = only(&store);
        assert_eq!(
            (listed.id, listed.title, listed.status, listed.created, listed.body),
            (task.id, task.title, task.status, task.created, task.body),
        );
    }

    #[test]
    fn title_is_the_first_heading_and_frontmatter_needs_no_quotes() {
        let (_dir, store) = store();
        let path = store.create(&sample()).unwrap();
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            "---\nstatus: in-progress\ncreated: 2026-12-01\n---\n\n\
             # fix: \"quoted\" title\n\n# Notes\n\nfirst line\n",
        );
    }

    #[test]
    fn locate_finds_the_backlog_of_an_enclosing_directory() {
        let (dir, store) = store();
        store.create(&sample()).unwrap();
        let nested = dir.path().join("src/deep");
        fs::create_dir_all(&nested).unwrap();
        assert_eq!(Store::locate(&nested).list().unwrap().len(), 1);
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
        fs::create_dir(store.root.join("notes")).unwrap();
        only(&store);
    }

    #[test]
    fn list_of_a_missing_root_is_empty() {
        let (_dir, store) = store();
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn multi_line_title_is_refused_before_creating_the_folder() {
        let (_dir, store) = store();
        let mut task = sample();
        task.title = "one\ntwo".into();
        assert!(matches!(store.create(&task), Err(Error::Format { .. })));
        assert!(store.list().unwrap().is_empty());
    }

    #[test]
    fn body_without_a_title_heading_is_a_format_error() {
        let (_dir, store) = store();
        let path = store.create(&sample()).unwrap();
        let text = fs::read_to_string(&path).unwrap().replace("# fix", "fix");
        fs::write(path, text).unwrap();
        assert!(matches!(store.list(), Err(Error::Format { .. })));
    }

    #[test]
    fn file_without_frontmatter_is_a_format_error() {
        let (_dir, store) = store();
        let path = store.create(&sample()).unwrap();
        fs::write(path, "just text").unwrap();
        assert!(matches!(store.list(), Err(Error::Format { .. })));
    }
}
