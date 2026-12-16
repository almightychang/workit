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
use std::time::Instant;

use libghostty_vt::mouse::{self, EncoderSize, Position};
use libghostty_vt::paste;
use libghostty_vt::render::{CellIterator, RenderState, RowIterator};
use libghostty_vt::screen::CellWide;
use libghostty_vt::style::{RgbColor, Underline};
use libghostty_vt::terminal::{Mode, Options, Terminal as Screen};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::Error;
use crate::status::{Heard, Reader, Report, Status};

const COLS: u16 = 80;
const ROWS: u16 = 24;
const SCROLLBACK: usize = 10_000;
/// The pixel size libghostty is told a cell has; workit draws no pixels.
const CELL: (u32, u32) = (8, 16);

pub struct Terminal {
    pub handle: Handle,
    killer: Box<dyn ChildKiller + Send + Sync>,
    /// The program's process, outside the sandbox's namespace.
    pub pid: Option<u32>,
    pub started: Instant,
}

pub use workit_protocol::{Cell, Frame};
use workit_protocol::{Mouse, MouseAction, MouseButton};

enum Message {
    Output(Vec<u8>),
    Input(Vec<u8>),
    Mouse(Mouse),
    /// Text pasted as one piece and sent with Enter, if the program takes
    /// pastes; answers whether it did.
    Paste(Vec<u8>, Sender<bool>),
    Resize { cols: u16, rows: u16 },
    /// The screen, and whether a person sees it, which marks the program's
    /// last report as seen.
    Frame { reply: Sender<Result<Frame, Error>>, seen: bool },
    Status(Sender<Option<Report>>),
}

impl Terminal {
    /// Runs `command`, calls `reported` each time the program reports a
    /// status other than its last, and `exited` once it ends.
    pub fn spawn(
        command: CommandBuilder,
        reported: impl Fn(Status) + Send + 'static,
        exited: impl FnOnce() + Send + 'static,
    ) -> Result<Terminal, Error> {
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
        thread::spawn(move || own(pair.master, writer, messages, ready, reported));
        let terminal = Terminal { handle: Handle { inbox }, killer, pid, started: Instant::now() };
        started.recv().map_err(|_| stopped())??;
        Ok(terminal)
    }

}

/// What reaches a terminal from any thread: its screen, and what is typed
/// and clicked into it. It does not keep the program running.
#[derive(Clone)]
pub struct Handle {
    inbox: Sender<Message>,
}

impl Handle {
    pub fn input(&self, bytes: Vec<u8>) {
        let _ = self.inbox.send(Message::Input(bytes));
    }

    pub fn mouse(&self, mouse: Mouse) {
        let _ = self.inbox.send(Message::Mouse(mouse));
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.inbox.send(Message::Resize { cols: cols.max(1), rows: rows.max(1) });
    }

    /// The screen as a person sees it.
    pub fn frame(&self) -> Result<Frame, Error> {
        self.screen(true)
    }

    /// The screen, read without a person seeing it.
    pub fn peek(&self) -> Result<Frame, Error> {
        self.screen(false)
    }

    fn screen(&self, seen: bool) -> Result<Frame, Error> {
        let (reply, frame) = mpsc::channel();
        self.inbox.send(Message::Frame { reply, seen }).map_err(|_| stopped())?;
        frame.recv().map_err(|_| stopped())?
    }

    /// Pastes the text and presses Enter; false, sending nothing, if the
    /// program does not take pastes, since each line would then run alone.
    pub fn paste(&self, text: &str) -> Result<bool, Error> {
        let (reply, pasted) = mpsc::channel();
        self.inbox.send(Message::Paste(text.as_bytes().to_vec(), reply)).map_err(|_| stopped())?;
        pasted.recv().map_err(|_| stopped())
    }

    /// The status the program last reported about itself, if any.
    pub fn status(&self) -> Result<Option<Report>, Error> {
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
    reported: impl Fn(Status),
) {
    let writer = Rc::new(RefCell::new(writer));
    let started = Screen::new(Options { cols: COLS, rows: ROWS, max_scrollback: SCROLLBACK })
        .map_err(Error::from)
        .and_then(|mut screen| {
            let answers = writer.clone();
            screen.on_pty_write(move |_, bytes| {
                let _ = answers.borrow_mut().write_all(bytes);
            })?;
            Ok((screen, Painter::new()?, Pointer::new()?))
        });
    let (mut screen, mut painter, mut pointer) = match started {
        Ok(parts) => {
            let _ = ready.send(Ok(()));
            parts
        }
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let (mut reader, mut status) = (Reader::default(), None::<Report>);
    let mut current = (COLS, ROWS);
    for message in messages {
        match message {
            Message::Output(bytes) => {
                for heard in reader.read(&bytes) {
                    match heard {
                        Heard::Query(answer) => {
                            let _ = writer.borrow_mut().write_all(&answer);
                        }
                        Heard::Report(heard) => {
                            let last = status.map(|report| report.status);
                            status = Report::heard(status, heard, Instant::now());
                            if let Some(report) = status.filter(|report| Some(report.status) != last) {
                                reported(report.status);
                            }
                        }
                    }
                }
                screen.vt_write(&bytes);
            }
            Message::Input(bytes) => {
                let _ = writer.borrow_mut().write_all(&bytes);
            }
            Message::Mouse(mouse) => {
                if let Ok(bytes) = pointer.encode(&screen, current, mouse) {
                    let _ = writer.borrow_mut().write_all(&bytes);
                }
            }
            Message::Resize { cols, rows } if (cols, rows) != current => {
                if screen.resize(cols, rows, CELL.0, CELL.1).is_err() || master.resize(size(cols, rows)).is_err() {
                    return;
                }
                current = (cols, rows);
            }
            Message::Resize { .. } => {}
            Message::Frame { reply, seen } => {
                if seen {
                    status = status.map(Report::viewed);
                }
                let _ = reply.send(painter.frame(&screen));
            }
            Message::Paste(mut text, reply) => {
                let takes_pastes = screen.mode(Mode::BRACKETED_PASTE).unwrap_or(false);
                let mut pasted = vec![0; text.len() + 16];
                let written = takes_pastes.then(|| paste::encode(&mut text, true, &mut pasted).ok()).flatten();
                if let Some(written) = written {
                    pasted.truncate(written);
                    pasted.push(b'\r');
                    let _ = writer.borrow_mut().write_all(&pasted);
                }
                let _ = reply.send(written.is_some());
            }
            Message::Status(reply) => {
                let _ = reply.send(status);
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
        Ok(Frame { cols, rows, cells, cursor, mouse: screen.is_mouse_tracking()? })
    }
}

/// libghostty's mouse encoder: it writes a mouse event the way the program
/// asked for the mouse, or nothing if it did not ask.
struct Pointer {
    encoder: mouse::Encoder<'static>,
    event: mouse::Event<'static>,
}

impl Pointer {
    fn new() -> Result<Pointer, Error> {
        Ok(Pointer { encoder: mouse::Encoder::new()?, event: mouse::Event::new()? })
    }

    fn encode(&mut self, screen: &Screen<'static, 'static>, (cols, rows): (u16, u16), mouse: Mouse) -> Result<Vec<u8>, Error> {
        let size = EncoderSize {
            screen_width: u32::from(cols) * CELL.0,
            screen_height: u32::from(rows) * CELL.1,
            cell_width: CELL.0,
            cell_height: CELL.1,
            padding_top: 0,
            padding_bottom: 0,
            padding_right: 0,
            padding_left: 0,
        };
        let held = mouse.button.is_some() && mouse.action != MouseAction::Release;
        self.encoder.set_options_from_terminal(screen).set_size(size).set_any_button_pressed(held);
        let action = match mouse.action {
            MouseAction::Press => mouse::Action::Press,
            MouseAction::Release => mouse::Action::Release,
            MouseAction::Motion => mouse::Action::Motion,
        };
        let button = mouse.button.map(|button| match button {
            MouseButton::Left => mouse::Button::Left,
            MouseButton::Middle => mouse::Button::Middle,
            MouseButton::Right => mouse::Button::Right,
            MouseButton::WheelUp => mouse::Button::Four,
            MouseButton::WheelDown => mouse::Button::Five,
        });
        let centre = |cell: u16, size: u32| (u32::from(cell) * size + size / 2) as f32;
        self.event.set_action(action).set_button(button).set_position(Position { x: centre(mouse.col, CELL.0), y: centre(mouse.row, CELL.1) });
        let mut bytes = Vec::new();
        self.encoder.encode_to_vec(&self.event, &mut bytes)?;
        Ok(bytes)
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
