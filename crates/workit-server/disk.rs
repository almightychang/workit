//! The folders workit owns under its home: a clone per project and a
//! worktree per Active Work, on a branch of its own that outlives it. The
//! folders follow the database: whatever is there for a Work that is not
//! Active is garbage.

use std::path::PathBuf;
use std::process::Command;

use crate::Error;
use workit_core::{Change, ProjectId, Server, WorkId, refused};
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

    pub fn clone_of(&self, project: ProjectId) -> String {
        format!("{}/projects/{project}", self.home)
    }

    pub fn workspace(&self, id: WorkId) -> String {
        format!("{}/workspaces/{id}", self.home)
    }

    /// What a sandbox of the Work may write.
    pub fn mounts(&self, server: &Server, id: WorkId) -> Result<Mounts, Error> {
        let home = std::env::home_dir().ok_or_else(|| Error::Path("~".into()))?;
        Ok(Mounts {
            workspace: self.workspace(id),
            git: format!("{}/.git", self.clone_of(project_of(server, id)?)),
            home: home.into_os_string().into_string().map_err(|home| Error::Path(home.into()))?,
        })
    }

    /// Makes what a change creates, before the change is committed.
    pub fn create(&self, server: &Server, change: &Change) -> Result<(), Error> {
        match change {
            Change::AddProject(id, project) => {
                git(&self.home, &["clone", "--quiet", &project.url.to_string(), &self.clone_of(*id)])
            }
            Change::CreateWorkspace(id) => self.add_worktree(project_of(server, *id)?, *id),
            _ => Ok(()),
        }
    }

    /// Removes the folders of Works that are not Active, keeping their
    /// branches, and returns what it could not remove.
    pub fn collect_garbage(&self, server: &Server) -> Vec<(String, Error)> {
        let mut left = Vec::new();
        let workspaces = format!("{}/workspaces", self.home);
        let Ok(folders) = std::fs::read_dir(&workspaces) else { return left };
        for folder in folders.flatten() {
            let name = folder.file_name().to_string_lossy().into_owned();
            let active = name.parse().is_ok_and(|id| server.host().workspaces.contains(&id));
            if !active && let Err(error) = std::fs::remove_dir_all(folder.path()) {
                left.push((format!("{workspaces}/{name}"), error.into()));
            }
        }
        for &project in server.db().projects.keys() {
            if let Err(error) = git(&self.clone_of(project), &["worktree", "prune"]) {
                left.push((self.clone_of(project), error));
            }
        }
        left
    }

    /// Starts a new Work from the remote's default branch, and a released
    /// one from where its branch left off.
    fn add_worktree(&self, project: ProjectId, id: WorkId) -> Result<(), Error> {
        let (clone, workspace, branch) = (self.clone_of(project), self.workspace(id), format!("workit/{id}"));
        git(&clone, &["fetch", "--quiet", "origin"])?;
        if git(&clone, &["rev-parse", "--verify", "--quiet", &format!("refs/heads/{branch}")]).is_ok() {
            git(&clone, &["worktree", "add", "--quiet", &workspace, &branch])
        } else {
            git(&clone, &["worktree", "add", "--quiet", "-b", &branch, &workspace, "origin/HEAD"])
        }
    }
}

fn project_of(server: &Server, id: WorkId) -> Result<ProjectId, Error> {
    server.db().works.ticket(id)?.project.ok_or(Error::from(refused!("{id} has no project to make a workspace from")))
}

fn git(cwd: &str, args: &[&str]) -> Result<(), Error> {
    std::fs::create_dir_all(cwd)?;
    let output = Command::new("git").current_dir(cwd).args(args).output()?;
    if output.status.success() {
        Ok(())
    } else {
        Err(Error::Git { args: args.join(" "), stderr: String::from_utf8_lossy(&output.stderr).trim().to_owned() })
    }
}
