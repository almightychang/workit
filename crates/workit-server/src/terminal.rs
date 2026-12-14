//! A program on a pseudo-terminal, its screen kept by libghostty. A thread
//! of its own owns the terminal and the screen, which may not cross
//! threads; the handle talks to it over a channel and ends the program when
//! dropped.

use std::cell::RefCell;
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
use crate::status::{Heard, Reader, Status};

const COLS: u16 = 80;
const ROWS: u16 = 24;
const SCROLLBACK: usize = 10_000;

pub struct Terminal {
    inbox: Sender<Message>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    /// The program's process, outside the sandbox's namespace.
    pub pid: Option<u32>,
    pub started: Instant,
}

pub use workit_protocol::{Cell, Frame};

enum Message {
    Output(Vec<u8>),
    Input(Vec<u8>),
    Resize { cols: u16, rows: u16 },
    Frame(Sender<Result<Frame, Error>>),
    Status(Sender<Option<(Status, Duration)>>),
}

impl Terminal {
    /// Runs `command`, and calls `exited` once the program ends.
    pub fn spawn(command: CommandBuilder, exited: impl FnOnce() + Send + 'static) -> Result<Terminal, Error> {
        let pair = native_pty_system().openpty(size(COLS, ROWS)).map_err(pty)?;
        let mut child = pair.slave.spawn_command(command).map_err(pty)?;
        drop(pair.slave);
        let killer = child.clone_killer();
        let pid = child.process_id();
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
        let terminal = Terminal { inbox, killer, pid, started: Instant::now() };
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

    /// The status the program last reported about itself, if any, and how
    /// long ago it changed to it.
    pub fn status(&self) -> Result<Option<(Status, Duration)>, Error> {
        let (reply, status) = mpsc::channel();
        self.inbox.send(Message::Status(reply)).map_err(|_| stopped())?;
        status.recv().map_err(|_| stopped())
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
    let (mut reader, mut status) = (Reader::default(), None::<(Status, Instant)>);
    let mut current = (COLS, ROWS);
    for message in messages {
        match message {
            Message::Output(bytes) => {
                for heard in reader.read(&bytes) {
                    match heard {
                        Heard::Query(answer) => {
                            let _ = writer.borrow_mut().write_all(&answer);
                        }
                        Heard::Report(reported) if reported != status.map(|(was, _)| was) => {
                            status = reported.map(|now| (now, Instant::now()));
                        }
                        Heard::Report(_) => {}
                    }
                }
                screen.vt_write(&bytes);
            }
            Message::Input(bytes) => {
                let _ = writer.borrow_mut().write_all(&bytes);
            }
            Message::Resize { cols, rows } if (cols, rows) != current => {
                if screen.resize(cols, rows, 8, 16).is_err() || master.resize(size(cols, rows)).is_err() {
                    return;
                }
                current = (cols, rows);
            }
            Message::Resize { .. } => {}
            Message::Frame(reply) => {
                let _ = reply.send(painter.frame(&screen));
            }
            Message::Status(reply) => {
                let _ = reply.send(status.map(|(now, since)| (now, since.elapsed())));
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
