//! Where workit keeps things under its home: the database, the server's
//! socket, a clone per project, the Desk's folder, and the folder holding
//! the Works' workspaces, which `workspace` keeps.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::process::Command;

use crate::Error;
use workit_core::{ProjectId, State, Url, WorkId, Workspace};
use crate::sandbox::Mounts;
use crate::workspace::Worktree;

pub struct Disk {
    home: String,
    server: String,
}

impl Disk {
    /// Makes the server's socket folder first, since every sandbox mounts it.
    pub fn new(home: PathBuf) -> Result<Disk, Error> {
        let server = workit_protocol::socket_folder(&home);
        std::fs::create_dir_all(&server)?;
        let text = |path: PathBuf| path.into_os_string().into_string().map_err(|path| Error::Path(path.into()));
        Ok(Disk { home: text(home)?, server: text(server)? })
    }

    pub fn home(&self) -> String {
        self.home.clone()
    }

    pub fn database(&self) -> String {
        format!("{}/workit.db", self.home)
    }

    pub fn clone_of(&self, project: &ProjectId) -> String {
        format!("{}/projects/{project}", self.home)
    }

    /// What a sandbox in a workspace of the project may write.
    pub fn mounts(&self, project: &ProjectId, workspace: String) -> Mounts {
        let git = Some(format!("{}/.git", self.clone_of(project)));
        Mounts { workspace, git, server: self.server.clone() }
    }

    /// What the Desk's sandbox may write: its folder, made if missing.
    pub fn desk_mounts(&self, workspace: String) -> Result<Mounts, Error> {
        std::fs::create_dir_all(&workspace)?;
        Ok(Mounts { workspace, git: None, server: self.server.clone() })
    }

    pub fn clone_project(&self, project: &ProjectId, url: &Url) -> Result<(), Error> {
        git(&self.home, &["clone", "--quiet", &url.to_string(), &self.clone_of(project)])?;
        Ok(())
    }

    /// The Active Works' workspaces, each a worktree of its project's clone.
    pub fn worktrees(&self, state: &State) -> BTreeMap<Workspace, Worktree> {
        let worktree = |work: &WorkId| Worktree { clone: self.clone_of(&state.works[work].project), branch: work.branch() };
        state.active().map(|work| (work.workspace(), worktree(work))).collect()
    }

    /// Removes the clones of projects a request made but never committed,
    /// and returns what it could not remove. A project's id is never made
    /// again, so this waits for the server to start.
    pub fn collect_clones(&self, state: &State) -> Vec<(String, Error)> {
        let folder = format!("{}/projects", self.home);
        let Ok(entries) = std::fs::read_dir(&folder) else { return Vec::new() };
        let known = |name: &str| name.parse().is_ok_and(|id| state.projects.contains_key(&id));
        let unknown = entries.flatten().filter(|entry| !known(&entry.file_name().to_string_lossy()));
        unknown
            .filter_map(|entry| std::fs::remove_dir_all(entry.path()).err().map(|error| (entry.path().display().to_string(), error.into())))
            .collect()
    }
}

/// Runs git in `cwd` and returns what it printed.
pub(crate) fn git(cwd: &str, args: &[&str]) -> Result<String, Error> {
    std::fs::create_dir_all(cwd)?;
    let output = Command::new("git").current_dir(cwd).args(args).output()?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(Error::Git { args: args.join(" "), stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned() })
    }
}
