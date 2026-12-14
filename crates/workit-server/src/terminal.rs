//! A program on a pseudo-terminal, its screen kept by libghostty. A thread
//! of its own owns the terminal and the screen, which may not cross
//! threads; the handle talks to it over a channel and ends the program when
//! dropped.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::fmt::Display;
use std::io::{Read, Write};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use libghostty_vt::render::{CellIterator, RenderState, RowIterator};
use libghostty_vt::screen::CellWide;
use libghostty_vt::style::{RgbColor, Underline};
use libghostty_vt::terminal::{Options, Terminal as Screen};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::Error;

const COLS: u16 = 80;
const ROWS: u16 = 24;
const SCROLLBACK: usize = 10_000;
/// A working agent redraws its spinner several times a second; one that
/// waits for a person writes nothing, but for a rare status line.
const WORKING_WINDOW: Duration = Duration::from_secs(2);
const WORKING_OUTPUTS: usize = 2;

pub struct Terminal {
    inbox: Sender<Message>,
    killer: Box<dyn ChildKiller + Send + Sync>,
}

/// The screen as it is now, row by row.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub cols: u16,
    pub rows: u16,
    pub cells: Vec<Cell>,
    pub cursor: Option<(u16, u16)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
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

enum Message {
    Output(Vec<u8>),
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Frame(Sender<Result<Frame, Error>>),
    IsWorking(Sender<bool>),
}

impl Terminal {
    /// Runs `command`, and calls `exited` once the program ends.
    pub fn spawn(command: CommandBuilder, exited: impl FnOnce() + Send + 'static) -> Result<Terminal, Error> {
        let pair = native_pty_system().openpty(size(COLS, ROWS)).map_err(pty)?;
        let mut child = pair.slave.spawn_command(command).map_err(pty)?;
        drop(pair.slave);
        let killer = child.clone_killer();
        let mut reader = pair.master.try_clone_reader().map_err(pty)?;
        let writer = pair.master.take_writer().map_err(pty)?;

        let (inbox, messages) = mpsc::channel();
        let output = inbox.clone();
        thread::spawn(move || {
            let mut buffer = [0; 64 * 1024];
            while let Ok(read @ 1..) = reader.read(&mut buffer) {
                if output.send(Message::Output(buffer[..read].to_vec())).is_err() {
                    return;
                }
            }
        });
        thread::spawn(move || {
            let _ = child.wait();
            exited();
        });
        let (ready, started) = mpsc::channel();
        thread::spawn(move || own(pair.master, writer, messages, ready));
        let terminal = Terminal { inbox, killer };
        started.recv().map_err(|_| stopped())??;
        Ok(terminal)
    }

    pub fn input(&self, bytes: Vec<u8>) {
        let _ = self.inbox.send(Message::Input(bytes));
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.inbox.send(Message::Resize { cols: cols.max(1), rows: rows.max(1) });
    }

    pub fn frame(&self) -> Result<Frame, Error> {
        let (reply, frame) = mpsc::channel();
        self.inbox.send(Message::Frame(reply)).map_err(|_| stopped())?;
        frame.recv().map_err(|_| stopped())?
    }

    /// Whether the program keeps writing: an agent that stopped waits for a
    /// person, whether its turn ended or it asked a question.
    pub fn is_working(&self) -> Result<bool, Error> {
        let (reply, working) = mpsc::channel();
        self.inbox.send(Message::IsWorking(reply)).map_err(|_| stopped())?;
        working.recv().map_err(|_| stopped())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = self.killer.kill();
    }
}

/// Feeds the program's output to the screen and the person's input to the
/// program, until the handle is dropped.
fn own(
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    messages: Receiver<Message>,
    ready: Sender<Result<(), Error>>,
) {
    let writer = Rc::new(RefCell::new(writer));
    let started = Screen::new(Options { cols: COLS, rows: ROWS, max_scrollback: SCROLLBACK })
        .map_err(Error::from)
        .and_then(|mut screen| {
            let answers = writer.clone();
            screen.on_pty_write(move |_, bytes| {
                let _ = answers.borrow_mut().write_all(bytes);
            })?;
            Ok((screen, Painter::new()?))
        });
    let (mut screen, mut painter) = match started {
        Ok(parts) => {
            let _ = ready.send(Ok(()));
            parts
        }
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let mut outputs = VecDeque::new();
    for message in messages {
        while outputs.front().is_some_and(|at: &Instant| at.elapsed() > WORKING_WINDOW) {
            outputs.pop_front();
        }
        match message {
            Message::Output(bytes) => {
                outputs.push_back(Instant::now());
                screen.vt_write(&bytes);
            }
            Message::Input(bytes) => {
                let _ = writer.borrow_mut().write_all(&bytes);
            }
            Message::Resize { cols, rows } => {
                if screen.resize(cols, rows, 8, 16).is_err() || master.resize(size(cols, rows)).is_err() {
                    return;
                }
            }
            Message::Frame(reply) => {
                let _ = reply.send(painter.frame(&screen));
            }
            Message::IsWorking(reply) => {
                let _ = reply.send(outputs.len() >= WORKING_OUTPUTS);
            }
        }
    }
}

/// libghostty's render objects, kept to turn the screen into frames.
struct Painter {
    state: RenderState<'static>,
    rows: RowIterator<'static>,
    cells: CellIterator<'static>,
}

impl Painter {
    fn new() -> Result<Painter, Error> {
        Ok(Painter { state: RenderState::new()?, rows: RowIterator::new()?, cells: CellIterator::new()? })
    }

    fn frame(&mut self, screen: &Screen<'static, 'static>) -> Result<Frame, Error> {
        let snapshot = self.state.update(screen)?;
        let (cols, rows) = (snapshot.cols()?, snapshot.rows()?);
        let cursor = match snapshot.cursor_viewport()? {
            Some(at) if snapshot.cursor_visible()? => Some((at.x, at.y)),
            _ => None,
        };
        let mut cells = Vec::with_capacity(usize::from(cols) * usize::from(rows));
        let mut row_it = self.rows.update(&snapshot)?;
        while let Some(row) = row_it.next() {
            let mut cell_it = self.cells.update(row)?;
            while let Some(cell) = cell_it.next() {
                let mut text = String::new();
                if cell.graphemes_len()? > 0 {
                    cell.graphemes_utf8(&mut text)?;
                }
                let style = cell.style()?;
                cells.push(Cell {
                    text,
                    fg: cell.fg_color()?.map(rgb),
                    bg: cell.bg_color()?.map(rgb),
                    bold: style.bold,
                    italic: style.italic,
                    faint: style.faint,
                    underline: style.underline != Underline::None,
                    inverse: style.inverse,
                    spacer: matches!(cell.raw_cell()?.wide()?, CellWide::SpacerTail | CellWide::SpacerHead),
                });
            }
        }
        Ok(Frame { cols, rows, cells, cursor })
    }
}

fn rgb(color: RgbColor) -> [u8; 3] {
    [color.r, color.g, color.b]
}

fn size(cols: u16, rows: u16) -> PtySize {
    PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }
}

fn pty(error: impl Display) -> Error {
    Error::Pty(error.to_string())
}

fn stopped() -> Error {
    Error::Pty("the terminal stopped".into())
}
