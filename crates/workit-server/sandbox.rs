//! The sandboxes the server runs: bwrap around one program on a terminal of
//! its own. They are the server's children: it starts and ends them, and
//! they end with it.

use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, Sender};

use portable_pty::CommandBuilder;

use crate::Error;
use crate::domain::{Change, SandboxId};
use crate::terminal::Terminal;

/// What sandboxes run: a person's shell, or the agent on a session.
pub struct Programs {
    pub shell: Vec<String>,
    pub agent: Vec<String>,
}

impl Programs {
    /// The program for a sandbox a request opened: the agent when the
    /// request runs a session in it, starting the session the request
    /// recorded or resuming one it did not; otherwise the shell.
    pub fn for_sandbox(&self, changes: &[Change], sandbox: &SandboxId) -> Vec<String> {
        let session = changes.iter().find_map(|change| match change {
            Change::Run(session, runs_in) if runs_in == sandbox => Some(session),
            _ => None,
        });
        let Some(session) = session else { return self.shell.clone() };
        let recorded = changes.iter().any(|change| matches!(change, Change::RecordSession(new, _) if new == session));
        let how = if recorded { "--session-id" } else { "--resume" };
        [self.agent.as_slice(), &[how.into(), session.to_string()]].concat()
    }
}

/// What a sandbox may write besides its workspace: the project's git
/// history, which commits go to, and the agents' own settings and
/// transcripts, so sessions can resume.
pub struct Mounts {
    pub workspace: String,
    pub git: String,
    pub home: String,
}

/// A program that ended, told apart from a later sandbox of the same id.
pub struct Exit {
    pub sandbox: SandboxId,
    run: u64,
}

pub struct Sandboxes {
    open: BTreeMap<SandboxId, (u64, Terminal)>,
    runs: u64,
    exits: Sender<Exit>,
    exited: Receiver<Exit>,
}

impl Default for Sandboxes {
    fn default() -> Sandboxes {
        let (exits, exited) = mpsc::channel();
        Sandboxes { open: BTreeMap::new(), runs: 0, exits, exited }
    }
}

impl Sandboxes {
    /// Runs `program` confined to the mounts. The sandbox counts as open
    /// only once `keep` takes it, so dropping it instead ends the program.
    pub fn start(&mut self, sandbox: &SandboxId, mounts: &Mounts, program: &[String]) -> Result<Started, Error> {
        self.runs += 1;
        let exit = Exit { sandbox: sandbox.clone(), run: self.runs };
        let exits = self.exits.clone();
        let terminal = Terminal::spawn(bwrap(sandbox, mounts, program), move || {
            let _ = exits.send(exit);
        })?;
        Ok(Started { sandbox: sandbox.clone(), run: self.runs, terminal })
    }

    pub fn keep(&mut self, started: Started) {
        self.open.insert(started.sandbox, (started.run, started.terminal));
    }

    pub fn end(&mut self, sandbox: &SandboxId) {
        self.open.remove(sandbox);
    }

    pub fn terminal(&self, sandbox: &SandboxId) -> Option<&Terminal> {
        self.open.get(sandbox).map(|(_, terminal)| terminal)
    }

    pub fn exited(&self) -> &Receiver<Exit> {
        &self.exited
    }

    /// Whether the program that ended still runs an open sandbox, rather
    /// than one the server already ended.
    pub fn is_current(&self, exit: &Exit) -> bool {
        self.open.get(&exit.sandbox).is_some_and(|(run, _)| *run == exit.run)
    }
}

pub struct Started {
    sandbox: SandboxId,
    run: u64,
    terminal: Terminal,
}

fn bwrap(sandbox: &SandboxId, mounts: &Mounts, program: &[String]) -> CommandBuilder {
    let Mounts { workspace, git, home } = mounts;
    let mut command = CommandBuilder::new("bwrap");
    command.args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp"]);
    command.args(["--unshare-pid", "--die-with-parent"]);
    command.args(["--bind", workspace, workspace, "--bind", git, git]);
    for own in [".claude", ".claude.json", ".codex"] {
        let path = format!("{home}/{own}");
        command.args(["--bind-try", &path, &path]);
    }
    command.args(["--chdir", workspace]);
    command.args(["--setenv", "WORKIT_SANDBOX", &sandbox.to_string()]);
    command.args(["--setenv", "CARGO_TARGET_DIR", &format!("{workspace}/target")]);
    command.args(["--setenv", "TERM", "xterm-256color", "--"]);
    command.args(program);
    command
}
