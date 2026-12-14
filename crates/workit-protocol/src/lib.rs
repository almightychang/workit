//! What clients and the server say over `workit.sock` in workit's home. Each
//! message is its length, four bytes little-endian, then its postcard body.
//! A connection carries requests one after another, each answered before
//! the next: the CLI sends one, the TUI keeps asking.

use std::io::{self, Read, Write};
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SOCKET: &str = "workit.sock";

/// What a client asks, refused unless its `version` of workit is the
/// server's.
#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub version: String,
    pub ask: Ask,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Ask {
    /// A command line: answered with `Reply::Output`.
    Run(Command),
    /// Every Work for the screens: `Reply::Overview`.
    Overview,
    /// Runs the Work's agent, resuming its conversation: `Reply::Opened`.
    Launch { work: String },
    /// Ends the Work's agent, keeping its workspace and conversation:
    /// `Reply::Done`.
    Stop { work: String },
    /// The Works related to this one, either way: `Reply::Neighbors`.
    Neighbors { work: String },
    /// A sandbox's screen at this size: `Reply::Screen`.
    Screen { sandbox: String, cols: u16, rows: u16 },
    /// Bytes typed into a sandbox: `Reply::Done`.
    Input { sandbox: String, bytes: Vec<u8> },
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Output(Output),
    Overview(Vec<Line>),
    Neighbors(Vec<Neighbor>),
    Opened { sandbox: String },
    Screen(Frame),
    Done,
    Refused(String),
}

/// A command line, run as if from `dir`.
#[derive(Debug, Serialize, Deserialize)]
pub struct Command {
    pub args: Vec<String>,
    pub dir: PathBuf,
    /// What was piped in, if anything was.
    pub stdin: Option<Vec<u8>>,
    /// The sandbox the command comes from, as its `WORKIT_SANDBOX` says.
    pub sandbox: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Output {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub code: u8,
}

/// A Work as the screens show it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub id: String,
    pub project: Option<String>,
    pub status: String,
    pub title: String,
    /// A Work it is blocked by is not finished.
    pub blocked: bool,
    pub workspace: Option<Workspace>,
    /// An agent conversation was started, so launching resumes it.
    pub conversation: bool,
    pub agent: Option<Agent>,
}

/// What a Work's workspace holds, as last measured; a measure is none until
/// taken.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    pub sandboxes: u16,
    /// Percent of one CPU its sandboxes used lately.
    pub cpu: Option<u16>,
    /// Bytes of memory its sandboxes hold.
    pub memory: Option<u64>,
    /// Bytes its folder takes on disk.
    pub disk: Option<u64>,
}

/// The Work's running agent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    pub sandbox: String,
    /// The program run as the agent, such as claude.
    pub program: String,
    /// Seconds since it started.
    pub running: u64,
    /// What it last reported, and how many seconds ago; none until it does.
    pub status: Option<(ProgramStatus, u64)>,
}

/// What a program reports about itself through OSC 7501.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProgramStatus {
    Idle,
    Working,
    /// Waits for a person to answer a question or grant something.
    Blocked,
    /// Finished its turn.
    Done,
    Error,
}

/// A Work related to another, and how, read from that other Work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Neighbor {
    pub link: Link,
    pub id: String,
    pub status: String,
    pub title: String,
}

/// How a Work relates to its neighbor: in its history, what it derives from
/// came before and what derives into it after; in its dependencies, what it
/// is blocked by comes before and what it blocks after.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Link {
    BlockedBy,
    Blocks,
    DerivesFrom,
    DerivesInto,
}

impl Link {
    pub fn name(self) -> &'static str {
        match self {
            Link::BlockedBy => "blocked-by",
            Link::Blocks => "blocks",
            Link::DerivesFrom => "derives-from",
            Link::DerivesInto => "derives-into",
        }
    }
}

/// A sandbox's screen, row by row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub cols: u16,
    pub rows: u16,
    pub cells: Vec<Cell>,
    pub cursor: Option<(u16, u16)>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Cell {
    pub text: String,
    pub fg: Option<[u8; 3]>,
    pub bg: Option<[u8; 3]>,
    pub bold: bool,
    pub italic: bool,
    pub faint: bool,
    pub underline: bool,
    pub inverse: bool,
    /// The right half of a wide character, drawn by its left half.
    pub spacer: bool,
}

pub fn encode(message: &impl Serialize) -> Vec<u8> {
    let body = postcard::to_stdvec(message).expect("messages are plain data");
    let length = u32::try_from(body.len()).expect("a message fits in 4 GiB");
    [length.to_le_bytes().as_slice(), &body].concat()
}

pub fn decode<T: DeserializeOwned>(body: &[u8]) -> io::Result<T> {
    postcard::from_bytes(body).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))
}

pub fn send(to: &mut impl Write, message: &impl Serialize) -> io::Result<()> {
    to.write_all(&encode(message))
}

pub fn receive<T: DeserializeOwned>(from: &mut impl Read) -> io::Result<T> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let mut body = vec![0; u32::from_le_bytes(length) as usize];
    from.read_exact(&mut body)?;
    decode(&body)
}
