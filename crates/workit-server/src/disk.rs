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
}

impl Disk {
    pub fn new(home: PathBuf) -> Result<Disk, Error> {
        let home = home.into_os_string().into_string().map_err(|home| Error::Path(home.into()))?;
        Ok(Disk { home })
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
        let home = std::env::home_dir().ok_or_else(|| Error::Path("~".into()))?;
        Ok(Mounts {
            workspace: self.workspace(id),
            git: format!("{}/.git", self.clone_of(project)),
            home: home.into_os_string().into_string().map_err(|home| Error::Path(home.into()))?,
        })
    }

    pub fn clone_project(&self, project: &ProjectId, url: &Url) -> Result<(), Error> {
        git(&self.home, &["clone", "--quiet", &url.to_string(), &self.clone_of(project)])?;
        Ok(())
    }

    /// Whether the Work's workspace holds changes git has not committed.
    pub fn is_dirty(&self, id: &WorkId) -> Result<bool, Error> {
        Ok(!git(&self.workspace(id), &["status", "--porcelain"])?.is_empty())
    }

    /// Removes the folders of Works that are not Active, keeping their
    /// branches, and returns what it could not remove.
    pub fn collect_garbage(&self, state: &State) -> Vec<(String, Error)> {
        let mut left = Vec::new();
        let workspaces = format!("{}/workspaces", self.home);
        let Ok(folders) = std::fs::read_dir(&workspaces) else { return left };
        for folder in folders.flatten() {
            let name = folder.file_name().to_string_lossy().into_owned();
            let active = name.parse().is_ok_and(|id| state.workspaces.contains(&id));
            if !active && let Err(error) = std::fs::remove_dir_all(folder.path()) {
                left.push((format!("{workspaces}/{name}"), error.into()));
            }
        }
        for project in state.projects.keys() {
            if let Err(error) = git(&self.clone_of(project), &["worktree", "prune"]) {
                left.push((self.clone_of(project), error));
            }
        }
        left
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
