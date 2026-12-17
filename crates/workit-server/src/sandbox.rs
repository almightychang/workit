//! The sandboxes the server runs: bwrap around one program on a terminal of
//! its own. They are the server's children: it starts and ends them, and
//! they end with it.

use std::collections::BTreeMap;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use portable_pty::CommandBuilder;

use crate::Error;
use crate::claude::Claude;
use crate::event::{Ended, Event};
use workit_core::{Agent, Program, SandboxId, State};
use crate::terminal::{Handle, Terminal};
use crate::usage;

/// What a Work's agent is told about workit on every launch, for its Work `{work}`.
const GUIDE: &str = include_str!("agent.md");
/// What a Work's agent reads first when its Work is delegated: prepare to
/// discuss and design it.
const START: &str = include_str!("start.md");
/// What the Desk reads first on a new conversation while there is no
/// project: greet a person new to workit and ask what to work on.
const WELCOME: &str = include_str!("welcome.md");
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
    /// The command line for a program a request started in `folder`: the
    /// shell, or the agent on its conversation, resumed if it was started
    /// before and its transcript was saved. An agent given `first` reads it
    /// before anything else; on a new conversation, given nothing, a Work's
    /// agent prepares to discuss its Work, and the Desk with no project yet
    /// greets the person.
    pub fn command(&self, before: &State, after: &State, program: &Program, folder: &str, first: Option<&str>) -> Vec<String> {
        let Program::Agent(agent) = program else { return self.shell.clone() };
        let session = &after.sessions[agent];
        let saved = self.claude.as_ref().is_none_or(|claude| claude.has_conversation(folder, session));
        let how = if before.sessions.contains_key(agent) && saved { "--resume" } else { "--session-id" };
        let guide = match agent {
            Agent::Work(id) => GUIDE.replace("{work}", &id.to_string()),
            Agent::Desk => DESK_GUIDE.into(),
        };
        let start = match agent {
            Agent::Work(id) if how == "--session-id" => Some(START.replace("{work}", &id.to_string())),
            Agent::Desk if how == "--session-id" && after.projects.is_empty() => Some(WELCOME.into()),
            _ => None,
        };
        let first = first.map(str::to_owned).or(start);
        let session = [how.into(), session.to_string(), "--append-system-prompt".into(), guide];
        [self.agent.as_slice(), &session, &first.into_iter().collect::<Vec<_>>()].concat()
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

/// Each open sandbox's terminal, for the connections to reach without
/// waiting on the event loop thread.
pub type Terminals = Arc<Mutex<BTreeMap<SandboxId, Handle>>>;

pub struct Sandboxes {
    open: BTreeMap<SandboxId, (u64, Terminal)>,
    reachable: Terminals,
    runs: u64,
    inbox: Sender<Event>,
}

impl Sandboxes {
    /// Sandboxes whose programs, when they end, say so in the inbox.
    pub fn new(inbox: Sender<Event>) -> Sandboxes {
        Sandboxes { open: BTreeMap::new(), reachable: Terminals::default(), runs: 0, inbox }
    }

    /// Runs `program` confined to the mounts. The sandbox counts as open
    /// only once `keep` takes it, so dropping it instead ends the program.
    pub fn start(&mut self, sandbox: &SandboxId, mounts: &Mounts, program: &[String]) -> Result<Started, Error> {
        self.runs += 1;
        let exit = Exit { sandbox: sandbox.clone(), run: self.runs };
        let (inbox, reports) = (self.inbox.clone(), self.inbox.clone());
        let reporting = sandbox.clone();
        let reported = move |status| {
            let _ = reports.send(Event::Reported { sandbox: reporting.clone(), status });
        };
        let terminal = Terminal::spawn(bwrap(sandbox, mounts, program), reported, move || {
            let _ = inbox.send(Event::Ended(Ended::Program(exit)));
        })?;
        Ok(Started { sandbox: sandbox.clone(), run: self.runs, terminal })
    }

    pub fn keep(&mut self, started: Started) {
        self.reachable.lock().unwrap().insert(started.sandbox.clone(), started.terminal.handle.clone());
        self.open.insert(started.sandbox, (started.run, started.terminal));
    }

    pub fn end(&mut self, sandbox: &SandboxId) {
        self.reachable.lock().unwrap().remove(sandbox);
        self.open.remove(sandbox);
    }

    /// The open sandbox the process runs in: the one whose program is the
    /// process or one of its ancestors.
    pub fn holding(&self, pid: u32) -> Option<SandboxId> {
        let programs: BTreeMap<u32, &SandboxId> = self.open.iter().filter_map(|(sandbox, (_, terminal))| Some((terminal.pid?, sandbox))).collect();
        usage::ancestry(pid).iter().find_map(|pid| programs.get(pid)).map(|sandbox| (*sandbox).clone())
    }

    pub fn reachable(&self) -> Terminals {
        self.reachable.clone()
    }

    pub fn terminal(&self, sandbox: &SandboxId) -> Option<&Terminal> {
        self.open.get(sandbox).map(|(_, terminal)| terminal)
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

/// The names under /dev of GPU devices: NVIDIA's, AMD's compute, and the
/// render nodes every vendor's driver makes.
const GPUS: [&str; 3] = ["nvidia", "kfd", "dri"];

/// The host's GPU devices, looked up at each start: their number differs
/// between hosts, and some appear only once a program first uses the GPU.
fn gpu_devices() -> Vec<String> {
    let names = std::fs::read_dir("/dev").into_iter().flatten().flatten().filter_map(|entry| entry.file_name().into_string().ok());
    names.filter(|name| GPUS.iter().any(|gpu| name.starts_with(gpu))).map(|name| format!("/dev/{name}")).collect()
}

fn bwrap(sandbox: &SandboxId, mounts: &Mounts, program: &[String]) -> CommandBuilder {
    let Mounts { workspace, git, home, server } = mounts;
    let mut command = CommandBuilder::new("bwrap");
    command.args(["--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp"]);
    for device in gpu_devices() {
        command.args(["--dev-bind", &device, &device]);
    }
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
    command.args(["--setenv", "CLAUDE_CODE_NO_FLICKER", "1"]);
    command.args(["--setenv", "TERM_PROGRAM", "ghostty"]);
    command.args(["--setenv", "TERM", "xterm-256color", "--"]);
    command.args(program);
    command
}
