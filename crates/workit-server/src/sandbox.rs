//! The sandboxes the server runs: bwrap around one program on a terminal of
//! its own. They are the server's children: it starts and ends them, and
//! they end with it.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

use portable_pty::CommandBuilder;

use crate::Error;
use crate::event::{Ended, Event};
use workit_agent::{Access, AccountStore};
use workit_core::SandboxId;
use crate::terminal::{Handle, Terminal};
use crate::usage;

/// What sandboxes run: a person's shell, or an agent on an account.
pub struct Programs {
    pub shell: Vec<String>,
    pub accounts: AccountStore,
}

/// What a sandbox may write: its folder, a Work's workspace or the Desk's;
/// and the project's git history, which a Work's commits go to. It also
/// reaches the server's socket folder, wherever the home is.
pub struct Mounts {
    pub workspace: String,
    pub git: Option<String>,
    pub server: String,
}

/// One run of a sandbox's program, told apart from the runs before and
/// after it.
#[derive(Clone)]
pub struct Run {
    pub sandbox: SandboxId,
    number: u64,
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
    pub fn start(&mut self, sandbox: &SandboxId, mounts: &Mounts, access: &Access, program: &[String]) -> Result<Started, Error> {
        self.runs += 1;
        let run = Run { sandbox: sandbox.clone(), number: self.runs };
        let (inbox, turns) = (self.inbox.clone(), self.inbox.clone());
        let turning = run.clone();
        let turned = move || {
            let _ = turns.send(Event::Ended(Ended::Turn(turning.clone())));
        };
        let terminal = Terminal::spawn(bwrap(sandbox, mounts, access, program), turned, move || {
            let _ = inbox.send(Event::Ended(Ended::Program(run)));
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

    pub fn is_open(&self, sandbox: &SandboxId) -> bool {
        self.open.contains_key(sandbox)
    }

    pub fn open(&self) -> impl Iterator<Item = &SandboxId> {
        self.open.keys()
    }

    pub fn terminal(&self, sandbox: &SandboxId) -> Option<&Terminal> {
        self.open.get(sandbox).map(|(_, terminal)| terminal)
    }

    /// Whether it is the run the sandbox is on, rather than one the server
    /// already ended.
    pub fn is_current(&self, run: &Run) -> bool {
        self.open.get(&run.sandbox).is_some_and(|(number, _)| *number == run.number)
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

fn bwrap(sandbox: &SandboxId, mounts: &Mounts, access: &Access, program: &[String]) -> CommandBuilder {
    let Mounts { workspace, git, server } = mounts;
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
    for path in &access.writes() {
        command.args([OsStr::new("--bind-try"), path.as_os_str(), path.as_os_str()]);
    }
    command.args(["--chdir", workspace]);
    command.args(["--setenv", "WORKIT_SANDBOX", &sandbox.to_string()]);
    command.args(["--setenv", "PATH", &path_with_workit()]);
    command.args(["--setenv", "CARGO_TARGET_DIR", &format!("{workspace}/target")]);
    for (variable, value) in &access.environment() {
        match value {
            Some(value) => command.args(["--setenv", variable, value]),
            None => command.args(["--unsetenv", variable]),
        };
    }
    command.args(["--setenv", "TERM_PROGRAM", "ghostty"]);
    command.args(["--setenv", "TERM", "xterm-256color", "--"]);
    command.args(program);
    command
}
