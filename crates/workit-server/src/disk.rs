//! The folders workit owns under its home: a clone per project and a
//! worktree per Active Work, on a branch of its own that outlives it. The
//! folders follow the database: whatever is there for a Work that is not
//! Active is garbage.

use std::path::PathBuf;
use std::process::Command;

use crate::Error;
use workit_core::{ProjectId, State, Url, WorkId};
use crate::sandbox::Mounts;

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

    pub fn database(&self) -> String {
        format!("{}/workit.db", self.home)
    }

    pub fn clone_of(&self, project: &ProjectId) -> String {
        format!("{}/projects/{project}", self.home)
    }

    pub fn workspace(&self, id: &WorkId) -> String {
        format!("{}/workspaces/{id}", self.home)
    }

    /// What a sandbox of the Work may write.
    pub fn mounts(&self, project: &ProjectId, id: &WorkId) -> Result<Mounts, Error> {
        let git = Some(format!("{}/.git", self.clone_of(project)));
        Ok(Mounts { workspace: self.workspace(id), git, home: user_home()?, server: self.server.clone() })
    }

    /// The Desk's folder, made if missing.
    pub fn desk(&self) -> Result<String, Error> {
        let folder = format!("{}/desk", self.home);
        std::fs::create_dir_all(&folder)?;
        Ok(folder)
    }

    /// What the Desk's sandbox may write.
    pub fn desk_mounts(&self) -> Result<Mounts, Error> {
        Ok(Mounts { workspace: self.desk()?, git: None, home: user_home()?, server: self.server.clone() })
    }

    pub fn clone_project(&self, project: &ProjectId, url: &Url) -> Result<(), Error> {
        git(&self.home, &["clone", "--quiet", &url.to_string(), &self.clone_of(project)])?;
        Ok(())
    }

    /// Whether the Work's workspace holds changes git has not committed.
    pub fn is_dirty(&self, id: &WorkId) -> Result<bool, Error> {
        Ok(!git(&self.workspace(id), &["status", "--porcelain"])?.is_empty())
    }

    /// Removes the folders the database does not name: workspaces of Works
    /// that are not Active, keeping their branches, and clones of projects a
    /// request made but never committed. Returns what it could not remove.
    pub fn collect_garbage(&self, state: &State) -> Vec<(String, Error)> {
        let mut left = self.remove_unnamed("workspaces", |name| name.parse().is_ok_and(|id| state.workspaces.contains(&id)));
        left.extend(self.remove_unnamed("projects", |name| name.parse().is_ok_and(|id| state.projects.contains_key(&id))));
        for project in state.projects.keys() {
            if let Err(error) = git(&self.clone_of(project), &["worktree", "prune"]) {
                left.push((self.clone_of(project), error));
            }
        }
        left
    }

    fn remove_unnamed(&self, folder: &str, named: impl Fn(&str) -> bool) -> Vec<(String, Error)> {
        let folder = format!("{}/{folder}", self.home);
        let Ok(entries) = std::fs::read_dir(&folder) else { return Vec::new() };
        let unnamed = entries.flatten().filter(|entry| !named(&entry.file_name().to_string_lossy()));
        unnamed
            .filter_map(|entry| std::fs::remove_dir_all(entry.path()).err().map(|error| (entry.path().display().to_string(), error.into())))
            .collect()
    }

    /// Starts a new Work from the remote's default branch, and a released
    /// one from where its branch left off.
    pub fn add_worktree(&self, project: &ProjectId, id: &WorkId) -> Result<(), Error> {
        let (clone, workspace, branch) = (self.clone_of(project), self.workspace(id), format!("workit/{id}"));
        git(&clone, &["fetch", "--quiet", "origin"])?;
        if git(&clone, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok() {
            git(&clone, &["worktree", "add", "--quiet", &workspace, &branch])?;
        } else {
            git(&clone, &["worktree", "add", "--quiet", "-b", &branch, &workspace, "origin/HEAD"])?;
        }
        Ok(())
    }
}

/// Runs git in `cwd` and returns what it printed.
fn git(cwd: &str, args: &[&str]) -> Result<String, Error> {
    std::fs::create_dir_all(cwd)?;
    let output = Command::new("git").current_dir(cwd).args(args).output()?;
    if output.status.success() {
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(Error::Git { args: args.join(" "), stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned() })
    }
}

fn user_home() -> Result<String, Error> {
    let home = std::env::home_dir().ok_or_else(|| Error::Path("~".into()))?;
    home.into_os_string().into_string().map_err(|home| Error::Path(home.into()))
}
