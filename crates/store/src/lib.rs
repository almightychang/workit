use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use jiff::civil::Date;
use serde::{Deserialize, Serialize};

use domain::{Project, Relation, Status, Task, TaskId};

const ROOT: &str = ".backlog";
const NO_PROJECT: &str = "_";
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

#[derive(Debug, Default)]
pub struct Listing {
    pub tasks: Vec<Task>,
    pub broken: Vec<Error>,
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
        let project_dir = self.project_dir(task.project.as_ref());
        let dir = project_dir.join(task.id.to_string());
        let path = dir.join(TASK_FILE);
        let text = render(task).map_err(|reason| Error::Invalid { path: path.clone(), reason })?;
        fs::create_dir_all(project_dir)?;
        fs::create_dir(dir)?;
        fs::write(&path, text)?;
        Ok(path)
    }

    pub fn list(&self) -> Result<Listing, Error> {
        let mut listing = Listing::default();
        for (ProjectFolder(project), project_dir) in subdirs(&self.root)? {
            for (id, dir) in subdirs::<TaskId>(&project_dir)? {
                let path = dir.join(TASK_FILE);
                match read(id, project.clone(), &path) {
                    Ok(task) => listing.tasks.push(task),
                    Err(reason) => listing.broken.push(Error::Invalid { path, reason }),
                }
            }
        }
        Ok(listing)
    }

    fn project_dir(&self, project: Option<&Project>) -> PathBuf {
        self.root.join(project.map_or(NO_PROJECT.to_owned(), Project::to_string))
    }
}

struct ProjectFolder(Option<Project>);

impl FromStr for ProjectFolder {
    type Err = domain::InvalidProject;

    fn from_str(name: &str) -> Result<ProjectFolder, Self::Err> {
        if name == NO_PROJECT {
            Ok(ProjectFolder(None))
        } else {
            name.parse().map(|project| ProjectFolder(Some(project)))
        }
    }
}

fn subdirs<Name: FromStr>(dir: &Path) -> Result<Vec<(Name, PathBuf)>, Error> {
    let entries = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    let mut found = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_str().and_then(|name| name.parse().ok());
        if let Some(name) = name
            && entry.file_type()?.is_dir()
        {
            found.push((name, entry.path()));
        }
    }
    Ok(found)
}

#[derive(Serialize, Deserialize)]
struct Frontmatter {
    status: Status,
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
        created: task.created,
        relations: task.relations.clone(),
    };
    let options = serde_saphyr::ser_options! { yaml_12: true, no_lang_directive: true };
    let yaml =
        serde_saphyr::to_string_with_options(&frontmatter, options).map_err(|e| e.to_string())?;
    Ok(format!("{FENCE}{yaml}{FENCE}\n{TITLE}{}\n\n{}", task.title, task.body))
}

fn read(id: TaskId, project: Option<Project>, path: &Path) -> Result<Task, String> {
    let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
    parse(id, project, &text)
}

fn parse(id: TaskId, project: Option<Project>, text: &str) -> Result<Task, String> {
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
        project,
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
        let mut tasks = store.list().unwrap().tasks;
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
            "---\nstatus: in-progress\ncreated: 2026-12-01\n---\n\n\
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
            "---\nstatus: in-progress\ncreated: 2026-12-01\nrelations:\n\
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
        assert_eq!(Store::locate(&nested).list().unwrap().tasks.len(), 1);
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
        fs::write(store.root.join("flashinfer/overview.md"), "").unwrap();
        fs::create_dir(store.root.join("flashinfer/notes")).unwrap();
        only(&store);
    }

    #[test]
    fn task_lives_in_its_project_folder() {
        let (dir, store) = store();
        let task = sample();
        let path = store.create(&task).unwrap();
        assert_eq!(path, dir.path().join(format!(".backlog/flashinfer/{}/task.md", task.id)));
    }

    #[test]
    fn task_without_a_project_sits_at_the_same_depth() {
        let (dir, store) = store();
        let mut task = sample();
        task.project = None;
        let path = store.create(&task).unwrap();
        assert_eq!(path, dir.path().join(format!(".backlog/_/{}/task.md", task.id)));
        assert_eq!(only(&store).project, None);
    }

    #[test]
    fn list_gathers_every_project() {
        let (_dir, store) = store();
        let mut other = sample();
        other.id = TaskId::new();
        other.project = project("zed-gstreamer");
        store.create(&sample()).unwrap();
        store.create(&other).unwrap();
        let mut projects: Vec<_> = store.list().unwrap().tasks.into_iter().map(|t| t.project).collect();
        projects.sort();
        assert_eq!(projects, [project("flashinfer"), project("zed-gstreamer")]);
    }

    #[test]
    fn list_of_a_missing_root_is_empty() {
        let (_dir, store) = store();
        assert!(store.list().unwrap().tasks.is_empty());
    }

    #[test]
    fn multi_line_title_is_refused_before_creating_the_folder() {
        let (_dir, store) = store();
        let mut task = sample();
        task.title = "one\ntwo".into();
        assert!(matches!(store.create(&task), Err(Error::Invalid { .. })));
        assert!(store.list().unwrap().tasks.is_empty());
    }

    fn listing_with_one_file_rewritten(edit: impl Fn(String) -> String) -> Listing {
        let (_dir, store) = store();
        let healthy = sample();
        let mut broken = sample();
        broken.id = TaskId::new();
        store.create(&healthy).unwrap();
        let path = store.create(&broken).unwrap();
        fs::write(&path, edit(fs::read_to_string(&path).unwrap())).unwrap();
        let listing = store.list().unwrap();
        assert_eq!(listing.tasks, [healthy]);
        listing
    }

    #[test]
    fn body_without_a_title_heading_is_reported_while_the_rest_list() {
        let listing = listing_with_one_file_rewritten(|text| text.replace("# fix", "fix"));
        assert!(matches!(listing.broken[..], [Error::Invalid { .. }]));
    }

    #[test]
    fn file_without_frontmatter_is_reported_while_the_rest_list() {
        let listing = listing_with_one_file_rewritten(|_| "just text".into());
        assert!(matches!(listing.broken[..], [Error::Invalid { .. }]));
    }
}
