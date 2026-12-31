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

pub fn socket_folder(home: &Path) -> PathBuf {
    home.join("run")
}

pub fn socket(home: &Path) -> PathBuf {
    socket_folder(home).join("workit.sock")
}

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

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    pub build: u64,
    pub ask: Ask,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, strum::IntoStaticStr)]
#[strum(serialize_all = "kebab-case")]
pub enum Ask {
    Projects,
    AddProject(Project),
    New { title: String, project: String },
    Works,
    Show { work: WorkId, at: Option<u32> },
    Revisions { work: WorkId },
    Neighbors { work: WorkId },
    Overview,
    Search { query: String },
    Edit { work: WorkId, edit: Box<Edit> },
    Watch { work: WorkId, url: String },
    Unwatch { work: WorkId, url: String },
    Changes { work: WorkId },
    Document(Reference),
    WriteDocument { document: Reference, text: Vec<u8> },
    DeleteDocument(Reference),
    Me,
    Doctor,
    Poke { sandbox: SandboxId, message: String },
    Launch { work: WorkId, account: Option<AccountName> },
    LaunchDesk,
    Stop { work: WorkId },
    Release { work: WorkId },
    Dismiss { work: WorkId },
    OpenShell { work: WorkId },
    Brief { work: WorkId },
    Peek { sandbox: SandboxId },
    Screen { sandbox: SandboxId, cols: u16, rows: u16, since: Option<u64> },
    Send { sandbox: SandboxId, input: Input },
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Edit {
    pub status: Option<Status>,
    pub project: Option<String>,
    pub title: Option<String>,
    pub blocked_by: Option<Vec<WorkId>>,
    pub derives_from: Option<Vec<WorkId>>,
    pub brief: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Input {
    Key(Key),
    Paste(String),
    Image { bytes: Vec<u8>, kind: ImageKind },
    Mouse(Mouse),
    Scroll(i16),
}

pub use terminput::{KeyCode, KeyEvent as Key, KeyModifiers};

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    Clipboard(String),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub frame: Frame,
    pub events: Vec<Event>,
    pub next: u64,
}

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
    Created(WorkId),
    Works(Vec<Listed>),
    Work(Box<Work>),
    Revisions(Vec<Revision>),
    Neighbors(Vec<Neighbor>),
    Watching(String),
    Changes(Vec<Changed>),
    Document(String),
    Place(Place),
    Needs(Vec<Need>),
    Overview(Overview),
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
    pub desk: Option<Agent>,
    pub works: Vec<Line>,
    pub limits: Vec<AccountLimits>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountLimits {
    pub account: AccountName,
    pub limits: Option<Vec<Limit>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    pub name: String,
    pub used: u16,
    pub resets_in: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Brief {
    pub revision: u32,
    pub created: String,
    pub body: String,
    pub documents: Vec<Document>,
}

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    pub id: WorkId,
    pub project: String,
    pub status: Status,
    pub title: String,
    pub blocked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Work {
    pub revision: u32,
    pub status: Status,
    pub project: String,
    pub created: String,
    pub blocked_by: Vec<WorkId>,
    pub derives_from: Vec<WorkId>,
    pub title: String,
    pub body: String,
    pub now: Option<Now>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Now {
    pub agent: Option<SandboxId>,
    pub account: Option<AccountName>,
    pub shells: Vec<SandboxId>,
    pub threads: Vec<Thread>,
    pub documents: Vec<Kept>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub name: String,
    pub bytes: u64,
    pub at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Revision {
    pub number: u32,
    pub at: Timestamp,
    pub status: Status,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Neighbor {
    pub link: Link,
    pub id: WorkId,
    pub status: Status,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Link {
    BlockedBy,
    Blocks,
    DerivesFrom,
    DerivesInto,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Changed {
    pub at: Timestamp,
    pub thread: String,
    pub change: Change,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Place {
    pub sandbox: SandboxId,
    pub work: Option<WorkId>,
    pub account: Option<AccountName>,
    pub session: Option<SessionId>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Need {
    pub what: String,
    pub fix: String,
    pub blocks: bool,
    pub met: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub id: WorkId,
    pub project: String,
    pub status: Status,
    pub title: String,
    pub blocked: bool,
    pub blocked_by: Vec<WorkId>,
    pub derives_from: Vec<WorkId>,
    pub workspace: Option<Usage>,
    pub conversation: bool,
    pub agent: Option<Agent>,
    pub shells: Vec<SandboxId>,
    pub inbox: Option<Notice>,
    pub threads: Vec<Thread>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub url: String,
    pub reference: String,
    pub pull: bool,
    pub number: u64,
    pub title: Option<String>,
    pub state: Option<ThreadState>,
    pub checks: Option<Checks>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    pub ago: u64,
    pub finished: bool,
    pub updates: Vec<(String, Change)>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub sandboxes: u16,
    pub cpu: Option<u16>,
    pub memory: Option<u64>,
    pub disk: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    pub sandbox: SandboxId,
    pub account: AccountName,
    pub running: u64,
    pub status: Option<Report>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub status: ProgramStatus,
    pub ago: u64,
    pub seen: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProgramStatus {
    Idle,
    Working,
    Blocked,
    Done,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub cols: u16,
    pub rows: u16,
    pub cells: Vec<Cell>,
    pub cursor: Option<(u16, u16)>,
    pub mouse: bool,
    pub links: Vec<String>,
    pub scrolled: u32,
}

impl Frame {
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
    pub spacer: bool,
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
