//! The sandboxes the server runs: bwrap around one program on a terminal of
//! its own. They are the server's children: it starts and ends them, and
//! they end with it.

use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, Sender};

use portable_pty::CommandBuilder;

use crate::Error;
use crate::claude::Claude;
use workit_core::{SandboxId, SessionId, State};
use crate::terminal::Terminal;
use crate::usage;

/// What a Work's agent is told about workit on every launch, for its Work `{work}`.
const GUIDE: &str = include_str!("agent.md");
/// What the Desk is told on every launch, and by `workit me`.
pub const DESK_GUIDE: &str = include_str!("desk.md");

/// What sandboxes run: a person's shell, or the agent on a session.
pub struct Programs {
    pub shell: Vec<String>,
    pub agent: Vec<String>,
    /// Where Claude Code keeps its files, when the agent is Claude Code.
    pub claude: Option<Claude>,
}

impl Programs {
    /// The program for a sandbox a request opened: the Work's agent when it
    /// runs there, resuming the Work's conversation once there is one to
    /// resume and starting it otherwise, reachable by Remote Control under the
    /// Work's id; the shell otherwise.
    pub fn for_sandbox(&self, before: &State, after: &State, sandbox: &SandboxId, workspace: &str) -> Vec<String> {
        let Some((work, _)) = after.running.iter().find(|(_, runs_in)| *runs_in == sandbox) else {
            return self.shell.clone();
        };
        let guide = GUIDE.replace("{work}", &work.to_string());
        self.agent_on(&after.sessions[work], before.sessions.contains_key(work), workspace, &work.to_string(), guide)
    }

    /// The Desk's agent, resuming its conversation like a Work's.
    pub fn for_desk(&self, before: &State, session: &SessionId, folder: &str) -> Vec<String> {
        self.agent_on(session, before.desk.session.is_some(), folder, "desk", DESK_GUIDE.into())
    }

    /// The agent on `session` in `folder`: resuming it if it was started
    /// before and its transcript was saved, starting it otherwise.
    fn agent_on(&self, session: &SessionId, started: bool, folder: &str, name: &str, guide: String) -> Vec<String> {
        let saved = self.claude.as_ref().is_none_or(|claude| claude.has_conversation(folder, session));
        let how = if started && saved { "--resume" } else { "--session-id" };
        let session = [how.into(), session.to_string(), "--remote-control".into(), name.into(), "--append-system-prompt".into(), guide];
        [self.agent.as_slice(), &session].concat()
    }
}

/// What a sandbox may write: its folder, a Work's workspace or the Desk's;
/// the project's git history, which a Work's commits go to; and the agents'
/// own settings and transcripts, so sessions can resume. It also reaches
/// the server's socket folder, wherever the home is.
pub struct Mounts {
    pub workspace: String,
    pub git: Option<String>,
    pub home: String,
    pub server: String,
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

    /// The open sandbox the process runs in: the one whose program is the
    /// process or one of its ancestors.
    pub fn holding(&self, pid: u32) -> Option<SandboxId> {
        let programs: BTreeMap<u32, &SandboxId> = self.open.iter().filter_map(|(sandbox, (_, terminal))| Some((terminal.pid?, sandbox))).collect();
        usage::ancestry(pid).iter().find_map(|pid| programs.get(pid)).map(|sandbox| (*sandbox).clone())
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

/// The host's PATH, led by the folder of this server's own binary, so the
/// `workit` a sandbox runs is the server's own version.
fn path_with_workit() -> String {
    let own = std::env::current_exe().ok().and_then(|exe| exe.parent().map(|folder| folder.display().to_string()));
    own.into_iter().chain(std::env::var("PATH").ok()).collect::<Vec<_>>().join(":")
}

fn bwrap(sandbox: &SandboxId, mounts: &Mounts, program: &[String]) -> CommandBuilder {
    let Mounts { workspace, git, home, server } = mounts;
    let mut command = CommandBuilder::new("bwrap");
    command.args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp"]);
    command.args(["--unshare-pid", "--die-with-parent"]);
    command.args(["--bind", workspace, workspace]);
    command.args(["--ro-bind", server, server]);
    if let Some(git) = git {
        command.args(["--bind", git, git]);
    }
    for own in [".claude", ".claude.json", ".codex"] {
        let path = format!("{home}/{own}");
        command.args(["--bind-try", &path, &path]);
    }
    command.args(["--chdir", workspace]);
    command.args(["--setenv", "WORKIT_SANDBOX", &sandbox.to_string()]);
    command.args(["--setenv", "PATH", &path_with_workit()]);
    command.args(["--setenv", "CARGO_TARGET_DIR", &format!("{workspace}/target")]);
    command.args(["--setenv", "DISABLE_AUTOUPDATER", "1"]);
    command.args(["--setenv", "TERM", "xterm-256color", "--"]);
    command.args(program);
    command
}
