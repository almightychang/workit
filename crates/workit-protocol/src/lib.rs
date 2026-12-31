//! What clients and the server say over `run/workit.sock` in workit's home. Each
//! message is its length, four bytes little-endian, then its postcard body.
//! A connection carries requests one after another, each answered before
//! the next: the CLI sends one, the TUI keeps asking.

pub use workit_core::watch::{Change, Checks, State as ThreadState};
use workit_core::document::Reference;
use workit_core::work::Status;
use workit_core::{AccountName, SandboxId, SessionId, WorkId};
use std::fs::File;
use std::hash::{DefaultHasher, Hasher};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// The folder holding the server's socket, which every sandbox mounts so
/// the `workit` inside reaches the server, even once a restarted server
/// has made the socket anew.
pub fn socket_folder(home: &Path) -> PathBuf {
    home.join("run")
}

pub fn socket(home: &Path) -> PathBuf {
    socket_folder(home).join("workit.sock")
}

/// The build of workit running in this process: a hash of its executable,
/// so a client and a server agree only when they are the same build. Read
/// through /proc, it names the build that started even if the file was
/// rebuilt since.
pub fn build() -> io::Result<u64> {
    let mut executable = File::open("/proc/self/exe")?;
    let (mut hasher, mut chunk) = (DefaultHasher::new(), vec![0; 1 << 20]);
    loop {
        match executable.read(&mut chunk)? {
            0 => return Ok(hasher.finish()),
            read => hasher.write(&chunk[..read]),
        }
    }
}

/// What a client asks, refused unless its `build` of workit is the
/// server's.
#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub build: u64,
    pub ask: Ask,
}

/// It goes by its name alone where what it carries is no one's to see.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, strum::IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum Ask {
    /// The repositories Works belong to: `Reply::Projects`.
    Projects,
    /// Clones a git repository as a project: `Reply::Done`.
    AddProject(Project),
    /// Makes a Work in the project of that name: `Reply::Created`.
    New { title: String, project: String },
    /// Every Work, by project, then status, then age: `Reply::Works`.
    Works,
    /// A Work as it is, or as its revision `at` left it: `Reply::Work`.
    Show { work: WorkId, at: Option<u32> },
    /// A Work's revisions, oldest first: `Reply::Revisions`.
    Revisions { work: WorkId },
    /// The Works related to one either way: `Reply::Neighbors`.
    Neighbors { work: WorkId },
    /// The Desk and every Work, for the screens: `Reply::Overview`.
    Overview,
    /// The Works a person's words find: `Reply::Found`.
    Search { query: String },
    /// Changes a Work: `Reply::Done`.
    Edit { work: WorkId, edit: Box<Edit> },
    /// Has a Work watch the issue or pull request at the URL:
    /// `Reply::Watching`.
    Watch { work: WorkId, url: String },
    Unwatch { work: WorkId, url: String },
    /// What changed on the threads a Work watches, oldest first:
    /// `Reply::Changes`.
    Changes { work: WorkId },
    /// A Work's document: `Reply::Document`.
    Document(Reference),
    /// Keeps the text as a Work's document, in place of what it held.
    WriteDocument { document: Reference, text: Vec<u8> },
    DeleteDocument(Reference),
    /// Where whoever asks runs, refused outside every sandbox:
    /// `Reply::Place`.
    Me,
    /// What workit needs from the machine the server runs on:
    /// `Reply::Needs`.
    Doctor,
    /// Pastes a message into a sandbox and presses Enter, naming whoever
    /// asks above it.
    Poke { sandbox: SandboxId, message: String },
    /// Runs the Work's agent, resuming its conversation, or beginning one on
    /// the account: `Reply::Opened`.
    Launch { work: WorkId, account: Option<AccountName> },
    /// Runs the Desk's agent, resuming its conversation, or beginning one:
    /// `Reply::Opened`.
    LaunchDesk,
    /// Ends the Work's agent, keeping its conversation and workspace:
    /// `Reply::Done`.
    Stop { work: WorkId },
    /// Ends a Work's workspace, keeping its branch; refused while the
    /// workspace holds uncommitted changes: `Reply::Done`.
    Release { work: WorkId },
    /// A person took the Work out of the Inbox: `Reply::Done`.
    Dismiss { work: WorkId },
    /// Opens a person's shell in the Work's workspace: `Reply::Opened`.
    OpenShell { work: WorkId },
    /// A Work's brief and its documents for a person to read: `Reply::Brief`.
    Brief { work: WorkId },
    /// A sandbox's screen as it is, read without a person seeing it:
    /// `Reply::Screen`.
    Peek { sandbox: SandboxId },
    /// A sandbox's screen at this size as a person sees it, and what its
    /// program did after `since`; nothing of that on a first look:
    /// `Reply::View`.
    Screen { sandbox: SandboxId, cols: u16, rows: u16, since: Option<u64> },
    /// What a person does to a sandbox: `Reply::Done`.
    Send { sandbox: SandboxId, input: Input },
}

/// What to set of a Work; what is none stays as it is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    pub status: Option<Status>,
    /// Its project, by name.
    pub project: Option<String>,
    pub title: Option<String>,
    /// The Works it waits for, in place of those it did.
    pub blocked_by: Option<Vec<WorkId>>,
    /// The Works it came from, in place of those before.
    pub derives_from: Option<Vec<WorkId>>,
    pub brief: Option<String>,
}

/// What a person does to a sandbox, which the server writes to its program
/// the way the program asked for it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Input {
    Key(Key),
    Paste(String),
    /// An image from the person's clipboard: the program gets a file
    /// holding it, pasted as its path.
    Image { bytes: Vec<u8>, kind: ImageKind },
    /// It reaches the program only if the program asked for the mouse, as
    /// in any terminal.
    Mouse(Mouse),
    /// Moves the screen through the lines that scrolled off it, up by a
    /// negative count.
    Scroll(i16),
}

pub use terminput::{KeyCode, KeyEvent as Key, KeyModifiers};

/// The images a person may paste, and the file extension each is kept as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageKind {
    Png,
    Jpeg,
    Gif,
    Webp,
}

impl ImageKind {
    pub const ALL: [ImageKind; 4] = [ImageKind::Png, ImageKind::Jpeg, ImageKind::Gif, ImageKind::Webp];

    pub fn mime(self) -> &'static str {
        match self {
            ImageKind::Png => "image/png",
            ImageKind::Jpeg => "image/jpeg",
            ImageKind::Gif => "image/gif",
            ImageKind::Webp => "image/webp",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            ImageKind::Png => "png",
            ImageKind::Jpeg => "jpg",
            ImageKind::Gif => "gif",
            ImageKind::Webp => "webp",
        }
    }
}

/// What a sandbox's program did that its screen does not show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    /// It put text on the clipboard.
    Clipboard(String),
}

/// A sandbox's screen as a person sees it, what its program did since they
/// last looked, and where to look from next time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub frame: Frame,
    pub events: Vec<Event>,
    pub next: u64,
}

/// What the mouse did at a cell of a sandbox's screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mouse {
    pub action: MouseAction,
    pub button: Option<MouseButton>,
    pub col: u16,
    pub row: u16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseAction {
    Press,
    Release,
    Motion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseButton {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Projects(Vec<Project>),
    /// The new Work's id.
    Created(WorkId),
    Works(Vec<Listed>),
    Work(Box<Work>),
    Revisions(Vec<Revision>),
    Neighbors(Vec<Neighbor>),
    /// The thread's own address, without what a person's URL had after it.
    Watching(String),
    Changes(Vec<Changed>),
    Document(String),
    Place(Place),
    Needs(Vec<Need>),
    Overview(Overview),
    /// The ids of the Works found, in no order.
    Found(Vec<WorkId>),
    Opened { sandbox: SandboxId },
    Screen(Frame),
    View(View),
    Brief(Brief),
    Done,
    Refused(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Overview {
    /// The Desk's agent, while it runs.
    pub desk: Option<Agent>,
    /// The most recently changed first.
    pub works: Vec<Line>,
    /// The usage limits of the Claude account agents share; none while
    /// workit does not know them.
    pub limits: Option<Vec<Limit>>,
}

/// A usage limit, as claude.ai last answered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    /// What it limits, as `5h`, `7d` or `Fable 7d`.
    pub name: String,
    /// Percent of it used.
    pub used: u16,
    /// Seconds until it resets, if claude.ai said.
    pub resets_in: Option<u64>,
}

/// A Work's brief as its latest version left it, and its documents.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Brief {
    pub revision: u32,
    pub created: String,
    /// Markdown.
    pub body: String,
    /// By name.
    pub documents: Vec<Document>,
}

/// A small text file a Work keeps outside its branch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Document {
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub url: String,
}

/// A Work among all of them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub id: WorkId,
    pub project: String,
    pub status: Status,
    pub title: String,
    /// A Work it is blocked by is not finished.
    pub blocked: bool,
}

/// All a revision says of a Work, and, of the current one, what goes on
/// around it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Work {
    pub revision: u32,
    pub status: Status,
    pub project: String,
    pub created: String,
    pub blocked_by: Vec<WorkId>,
    pub derives_from: Vec<WorkId>,
    pub title: String,
    /// Markdown.
    pub body: String,
    pub now: Option<Now>,
}

/// What is open in a Work, what it watches and what it keeps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Now {
    /// The sandbox its agent runs in.
    pub agent: Option<SandboxId>,
    /// The account its agent's conversation is held on, once started.
    pub account: Option<AccountName>,
    /// The sandboxes of a person's shells.
    pub shells: Vec<SandboxId>,
    pub threads: Vec<Thread>,
    pub documents: Vec<Kept>,
}

/// A document a Work keeps, without its text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub name: String,
    pub bytes: u64,
    /// When it was last written.
    pub at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Revision {
    pub number: u32,
    pub at: Timestamp,
    pub status: Status,
    pub title: String,
}

/// A Work related to another, and how, read from that other Work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Neighbor {
    pub link: Link,
    pub id: WorkId,
    pub status: Status,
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

/// Something that changed on a thread a Work watches.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Changed {
    pub at: Timestamp,
    /// The thread's address.
    pub thread: String,
    pub change: Change,
}

/// The sandbox a process runs in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub sandbox: SandboxId,
    /// The Work whose workspace it is open in; none for the Desk's.
    pub work: Option<WorkId>,
    /// The account of the agent in it; none in a person's shell.
    pub account: Option<AccountName>,
    /// The conversation of the agent in it; none in a person's shell.
    pub session: Option<SessionId>,
}

/// Something workit needs, whether the machine has it, and how to get it.
/// One that blocks keeps every agent from running, the Desk's too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Need {
    pub what: String,
    pub fix: String,
    pub blocks: bool,
    pub met: bool,
}

/// A Work as the screens show it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub id: WorkId,
    pub project: String,
    pub status: Status,
    pub title: String,
    /// A Work it is blocked by is not finished.
    pub blocked: bool,
    /// The Works it waits for.
    pub blocked_by: Vec<WorkId>,
    /// The Works it came out of.
    pub derives_from: Vec<WorkId>,
    pub workspace: Option<Usage>,
    /// An agent conversation was started, so launching resumes it.
    pub conversation: bool,
    pub agent: Option<Agent>,
    /// The sandboxes of a person's shells open in its workspace.
    pub shells: Vec<SandboxId>,
    /// What a person is to check on it, if anything.
    pub inbox: Option<Notice>,
    /// The issues and pull requests it watches.
    pub threads: Vec<Thread>,
}

/// An issue or a pull request, as workit last saw it; none of it is seen
/// until workit first looks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub url: String,
    /// How the forge refers to it, as `owner/name#12`.
    pub reference: String,
    pub pull: bool,
    pub number: u64,
    pub title: Option<String>,
    pub state: Option<ThreadState>,
    pub checks: Option<Checks>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    /// Seconds since the latest news came.
    pub ago: u64,
    /// The forge finished the Work.
    pub finished: bool,
    /// What changed on its threads: each thread's address, and the change.
    pub updates: Vec<(String, Change)>,
}

/// What a Work's workspace uses, as last measured; a measure is none until
/// taken.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Usage {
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
    pub sandbox: SandboxId,
    /// The account it works on, such as `claude`.
    pub account: AccountName,
    /// Seconds since it started.
    pub running: u64,
    /// What it last reported; none until it does.
    pub status: Option<Report>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub status: ProgramStatus,
    /// Seconds since it changed to this status.
    pub ago: u64,
    /// Whether a person has seen the agent's screen since.
    pub seen: bool,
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

/// A sandbox's screen, row by row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub cols: u16,
    pub rows: u16,
    pub cells: Vec<Cell>,
    pub cursor: Option<(u16, u16)>,
    /// The program asked for the mouse, so a drag is its own to read.
    pub mouse: bool,
    /// The links cells point into.
    pub links: Vec<String>,
    /// How many lines the screen is moved up from the program's latest
    /// output; 0 shows it.
    pub scrolled: u32,
}

impl Frame {
    /// The screen as text, a line a row, without the blank rows below the
    /// last written one.
    pub fn lines(&self) -> Vec<String> {
        let mut lines: Vec<String> = self
            .cells
            .chunks(usize::from(self.cols))
            .map(|row| row.iter().filter(|cell| !cell.spacer).map(|cell| if cell.text.is_empty() { " " } else { &cell.text }).collect::<String>().trim_end().to_owned())
            .collect();
        let written = lines.iter().rposition(|line| !line.is_empty()).map_or(0, |last| last + 1);
        lines.truncate(written);
        lines
    }

    /// The text from one cell to another, as a terminal selects it: the rest
    /// of the first row, the rows between, and the last row up to the cell,
    /// each row's trailing blanks dropped. Cells are `(col, row)`, in either
    /// order.
    pub fn text(&self, from: (u16, u16), to: (u16, u16)) -> String {
        let [(first_col, first_row), (last_col, last_row)] = ordered(from, to);
        let rows = (first_row..=last_row.min(self.rows.saturating_sub(1))).map(|row| {
            let start = if row == first_row { first_col } else { 0 };
            let end = if row == last_row { last_col.min(self.cols.saturating_sub(1)) } else { self.cols.saturating_sub(1) };
            let at = |col: u16| &self.cells[usize::from(row) * usize::from(self.cols) + usize::from(col)];
            let cells = (start..=end).map(at).filter(|cell| !cell.spacer);
            cells.map(|cell| if cell.text.is_empty() { " " } else { &cell.text }).collect::<String>().trim_end().to_owned()
        });
        rows.collect::<Vec<_>>().join("\n")
    }
}

/// Two cells, the one that comes first on the screen first.
pub fn ordered(a: (u16, u16), b: (u16, u16)) -> [(u16, u16); 2] {
    if (a.1, a.0) <= (b.1, b.0) { [a, b] } else { [b, a] }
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
    /// Where the cell links to, among its frame's `links`.
    pub link: Option<u16>,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(rows: &[&str]) -> Frame {
        let cols = rows.iter().map(|row| row.chars().count()).max().unwrap_or(0) as u16;
        let cell = |text: char| Cell { text: if text == ' ' { String::new() } else { text.into() }, ..Cell::default() };
        let cells = rows.iter().flat_map(|row| row.chars().chain(std::iter::repeat(' ')).take(usize::from(cols)).map(cell)).collect();
        Frame { cols, rows: rows.len() as u16, cells, cursor: None, mouse: false, links: Vec::new(), scrolled: 0 }
    }

    #[test]
    fn selected_text_runs_from_cell_to_cell_like_a_terminals() {
        let screen = frame(&["first line  ", "second", "third line"]);
        assert_eq!(screen.text((6, 0), (4, 2)), "line\nsecond\nthird", "rows end without their blanks");
        assert_eq!(screen.text((4, 2), (6, 0)), "line\nsecond\nthird", "dragged backwards");
        assert_eq!(screen.text((0, 1), (2, 1)), "sec");
    }
}
