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

use libghostty_vt::mouse::{self, EncoderSize, Position};
use libghostty_vt::paste;
use libghostty_vt::key::KittyKeyFlags;
use libghostty_vt::render::{CellIterator, RenderState, RowIterator};
use libghostty_vt::screen::CellWide;
use libghostty_vt::style::{RgbColor, Underline};
use libghostty_vt::terminal::{ClipboardWrite, Mode, Options, Point, PointCoordinate, ScrollViewport, Terminal as Screen};
use terminput::{Encoding, KittyFlags};
use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::Error;
use crate::status::{Heard, Reader, Report, ends_turn, find};

const COLS: u16 = 80;
const ROWS: u16 = 24;
const SCROLLBACK: usize = 10_000;
/// The pixel size libghostty is told a cell has; workit draws no pixels.
const CELL: (u32, u32) = (8, 16);
/// How many of the program's latest events are kept for a person to see.
const KEPT: usize = 16;
/// The most text a program may put on a person's clipboard at once.
const CLIPBOARD: usize = 1 << 20;
/// How a program turns synchronized output on before it draws a screen, and
/// off once the screen is whole.
const SYNC_ON: &[u8] = b"\x1b[?2026h";
const SYNC_OFF: &[u8] = b"\x1b[?2026l";
/// How long a program may take to draw a screen, as Ghostty allows.
const SYNC_TIMEOUT: Duration = Duration::from_secs(1);

pub struct Terminal {
    pub handle: Handle,
    killer: Box<dyn ChildKiller + Send + Sync>,
    /// The program's process, outside the sandbox's namespace.
    pub pid: Option<u32>,
    pub started: Instant,
}

pub use workit_protocol::{Cell, Frame, View};
use workit_protocol::{Event, ImageKind, Input, Key, Mouse, MouseAction, MouseButton};

enum Message {
    Output(Vec<u8>),
    /// Bytes for the program as they are.
    Input(Vec<u8>),
    /// What a person does, written the way the program asked for it.
    Send(Input),
    /// Text pasted as one piece and sent with Enter, if the program takes
    /// pastes; answers whether it did.
    Paste(Vec<u8>, Sender<bool>),
    Resize { cols: u16, rows: u16 },
    /// The screen, and whether a person sees it, which marks the program's
    /// last report as seen.
    Frame { reply: Sender<Result<Frame, Error>>, seen: bool },
    /// The screen a person sees, with what the program did after `since`.
    View { reply: Sender<Result<View, Error>>, since: Option<u64> },
    Status(Sender<Option<Report>>),
}

impl Terminal {
    /// Runs `command`, calls `turned` each time the program ends a turn, and
    /// `exited` once it ends.
    pub fn spawn(
        command: CommandBuilder,
        turned: impl Fn() + Send + 'static,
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
        thread::spawn(move || own(pair.master, writer, messages, ready, turned, pid));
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

    pub fn send(&self, input: Input) {
        let _ = self.inbox.send(Message::Send(input));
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

    /// The screen as a person sees it, and what the program did after
    /// `since`; nothing of that on a first look, so what a program did
    /// while no one watched reaches no one.
    pub fn view(&self, since: Option<u64>) -> Result<View, Error> {
        let (reply, view) = mpsc::channel();
        self.inbox.send(Message::View { reply, since }).map_err(|_| stopped())?;
        view.recv().map_err(|_| stopped())?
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
/// program, until the handle is dropped. `pid` is the program's, whose
/// own /tmp takes the images pasted into it.
fn own(
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    messages: Receiver<Message>,
    ready: Sender<Result<(), Error>>,
    turned: impl Fn(),
    pid: Option<u32>,
) {
    let writer = Rc::new(RefCell::new(writer));
    let events = Rc::new(RefCell::new(Events::default()));
    let started = Screen::new(Options { cols: COLS, rows: ROWS, max_scrollback: SCROLLBACK })
        .map_err(Error::from)
        .and_then(|mut screen| {
            let answers = writer.clone();
            screen.on_pty_write(move |_, bytes| {
                let _ = answers.borrow_mut().write_all(bytes);
            })?;
            let copied = events.clone();
            screen.on_clipboard_write(move |_, write| {
                if let Some(text) = plain_text(&write) {
                    copied.borrow_mut().push(Event::Clipboard(text));
                }
                Ok(())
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
    let mut images = Images { pid, pasted: 0 };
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
                            if ends_turn(last, status.map(|report| report.status)) {
                                turned();
                            }
                        }
                    }
                }
                painter.write(&mut screen, &bytes);
            }
            Message::Input(bytes) => {
                let _ = writer.borrow_mut().write_all(&bytes);
            }
            Message::Send(input) => {
                let typing = matches!(input, Input::Key(_) | Input::Paste(_) | Input::Image { .. });
                let bytes = match input {
                    Input::Key(key) => typed(&screen, key),
                    Input::Paste(text) => pasted(&screen, text.as_bytes()).0,
                    Input::Image { bytes, kind } => images.keep(&bytes, kind).map_or_else(Vec::new, |path| pasted(&screen, path.as_bytes()).0),
                    Input::Mouse(mouse) => pointer.encode(&screen, current, mouse).unwrap_or_default(),
                    Input::Scroll(by) => {
                        screen.scroll_viewport(ScrollViewport::Delta(by.into()));
                        Vec::new()
                    }
                };
                if typing {
                    screen.scroll_viewport(ScrollViewport::Bottom);
                }
                let _ = writer.borrow_mut().write_all(&bytes);
            }
            Message::Resize { cols, rows } if (cols, rows) != current => {
                if screen.resize(cols, rows, CELL.0, CELL.1).is_err() || master.resize(size(cols, rows)).is_err() {
                    return;
                }
                current = (cols, rows);
                painter.shown = Shown::Live;
            }
            Message::Resize { .. } => {}
            Message::Frame { reply, seen } => {
                if seen {
                    status = status.map(Report::viewed);
                }
                let _ = reply.send(painter.frame(&screen));
            }
            Message::View { reply, since } => {
                status = status.map(Report::viewed);
                let events = events.borrow();
                let view = painter.frame(&screen).map(|frame| View { frame, events: events.since(since), next: events.next });
                let _ = reply.send(view);
            }
            Message::Paste(text, reply) => {
                let (mut pasted, bracketed) = pasted(&screen, &text);
                if bracketed {
                    pasted.push(b'\r');
                    let _ = writer.borrow_mut().write_all(&pasted);
                }
                let _ = reply.send(bracketed);
            }
            Message::Status(reply) => {
                let _ = reply.send(status);
            }
        }
    }
}

/// What the program did lately that its screen does not show, oldest
/// first, each counted.
#[derive(Default)]
struct Events {
    next: u64,
    kept: VecDeque<Event>,
}

impl Events {
    fn push(&mut self, event: Event) {
        if self.kept.len() == KEPT {
            self.kept.pop_front();
        }
        self.kept.push_back(event);
        self.next += 1;
    }

    /// What happened after `since`; nothing for a first look.
    fn since(&self, since: Option<u64>) -> Vec<Event> {
        let Some(since) = since else { return Vec::new() };
        let oldest = self.next - self.kept.len() as u64;
        let skipped = since.saturating_sub(oldest).min(self.kept.len() as u64);
        self.kept.iter().skip(skipped as usize).cloned().collect()
    }
}

/// The text a program put on the clipboard, if it put text there and not
/// too much of it.
fn plain_text(write: &ClipboardWrite) -> Option<String> {
    let text = write.contents().find(|content| content.mime.starts_with("text/plain"))?;
    (text.data.len() <= CLIPBOARD).then(|| text.data.to_owned())
}

/// The key as the program asked keys to come: in the kitty keyboard
/// protocol once it turned that on, as xterm sends them before.
fn typed(screen: &Screen<'static, 'static>, key: Key) -> Vec<u8> {
    let flags = screen.kitty_keyboard_flags().unwrap_or(KittyKeyFlags::DISABLED);
    let encoding = if flags.is_empty() { Encoding::Xterm } else { Encoding::Kitty(kitty(flags)) };
    let mut buffer = [0; 64];
    match terminput::Event::Key(key).encode(&mut buffer, encoding) {
        Ok(written) => buffer[..written].to_vec(),
        Err(_) => Vec::new(),
    }
}

/// libghostty's kitty keyboard flags as terminput names them.
fn kitty(flags: KittyKeyFlags) -> KittyFlags {
    [
        (KittyKeyFlags::DISAMBIGUATE, KittyFlags::DISAMBIGUATE_ESCAPE_CODES),
        (KittyKeyFlags::REPORT_EVENTS, KittyFlags::REPORT_EVENT_TYPES),
        (KittyKeyFlags::REPORT_ALTERNATES, KittyFlags::REPORT_ALTERNATE_KEYS),
        (KittyKeyFlags::REPORT_ALL, KittyFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES),
    ]
    .into_iter()
    .filter(|(ghostty, _)| flags.contains(*ghostty))
    .fold(KittyFlags::empty(), |all, (_, terminput)| all | terminput)
}

/// The text as the program takes a paste, and whether it takes pastes:
/// bracketed once it asked for that, its line ends made Enter before.
fn pasted(screen: &Screen<'static, 'static>, text: &[u8]) -> (Vec<u8>, bool) {
    let bracketed = screen.mode(Mode::BRACKETED_PASTE).unwrap_or(false);
    let (mut text, mut pasted) = (text.to_vec(), vec![0; text.len() + 16]);
    match paste::encode(&mut text, bracketed, &mut pasted) {
        Ok(written) => {
            pasted.truncate(written);
            (pasted, bracketed)
        }
        Err(_) => (Vec::new(), false),
    }
}

/// Images pasted into the program, each kept as a file in the sandbox's
/// own /tmp, which goes with it.
struct Images {
    pid: Option<u32>,
    pasted: u32,
}

impl Images {
    /// Keeps the image and returns its path as the program sees it.
    fn keep(&mut self, bytes: &[u8], kind: ImageKind) -> Option<String> {
        self.pasted += 1;
        let path = format!("/tmp/workit-paste-{}.{}", self.pasted, kind.extension());
        std::fs::write(format!("/proc/{}/root{path}", inside(self.pid?)?), bytes).ok()?;
        Some(path)
    }
}

/// The sandbox's first process: bwrap's child, which bwrap starts in the
/// sandbox's own mounts while bwrap itself stays outside them.
fn inside(bwrap: u32) -> Option<u32> {
    let children = std::fs::read_to_string(format!("/proc/{bwrap}/task/{bwrap}/children")).ok()?;
    children.split_whitespace().next()?.parse().ok()
}

/// What a person is shown: the screen as it is, or as it was before the
/// program began to draw the next.
enum Shown {
    Live,
    Snapshot { frame: Frame, since: Instant },
}

/// Writes the program's output to the screen and turns the screen into
/// frames, with libghostty's render objects.
struct Painter {
    shown: Shown,
    splitter: Splitter,
    state: RenderState<'static>,
    rows: RowIterator<'static>,
    cells: CellIterator<'static>,
}

impl Painter {
    fn new() -> Result<Painter, Error> {
        Ok(Painter { shown: Shown::Live, splitter: Splitter::default(), state: RenderState::new()?, rows: RowIterator::new()?, cells: CellIterator::new()? })
    }

    fn write(&mut self, screen: &mut Screen<'static, 'static>, output: &[u8]) {
        let (whole, drawing) = self.splitter.split(output);
        screen.vt_write(&whole);
        if !screen.mode(Mode::SYNC_OUTPUT).unwrap_or(false) {
            self.shown = if drawing.is_empty() { Shown::Live } else { self.snapshot(screen) };
        }
        screen.vt_write(&drawing);
    }

    fn snapshot(&mut self, screen: &Screen<'static, 'static>) -> Shown {
        self.paint(screen).map_or(Shown::Live, |frame| Shown::Snapshot { frame, since: Instant::now() })
    }

    fn frame(&mut self, screen: &Screen<'static, 'static>) -> Result<Frame, Error> {
        match &self.shown {
            Shown::Snapshot { frame, since } if since.elapsed() < SYNC_TIMEOUT => Ok(frame.clone()),
            Shown::Snapshot { .. } | Shown::Live => self.paint(screen),
        }
    }

    fn paint(&mut self, screen: &Screen<'static, 'static>) -> Result<Frame, Error> {
        let snapshot = self.state.update(screen)?;
        let (cols, rows) = (snapshot.cols()?, snapshot.rows()?);
        let cursor = match snapshot.cursor_viewport()? {
            Some(at) if snapshot.cursor_visible()? => Some((at.x, at.y)),
            _ => None,
        };
        let mut cells = Vec::with_capacity(usize::from(cols) * usize::from(rows));
        let mut links = Links::default();
        let mut row_it = self.rows.update(&snapshot)?;
        for y in 0.. {
            let Some(row) = row_it.next() else { break };
            let mut cell_it = self.cells.update(row)?;
            for x in 0.. {
                let Some(cell) = cell_it.next() else { break };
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
                    link: if cell.raw_cell()?.has_hyperlink()? { links.at(screen, x, y) } else { None },
                });
            }
        }
        let scrollbar = screen.scrollbar()?;
        let scrolled = scrollbar.total.saturating_sub(scrollbar.offset + scrollbar.len);
        Ok(Frame { cols, rows, cells, cursor, mouse: screen.is_mouse_tracking()?, links: links.uris, scrolled: u32::try_from(scrolled).unwrap_or(u32::MAX) })
    }
}

/// Splits a program's output where it begins a screen it has not finished.
#[derive(Default)]
struct Splitter {
    /// The start of a sequence the last read cut off.
    cut: Vec<u8>,
}

impl Splitter {
    /// The output up to the unfinished screen, and that screen's.
    fn split(&mut self, output: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let mut whole = [&self.cut, output].concat();
        self.cut = whole.split_off(whole.len() - cut_off(&whole));
        let finished = whole.windows(SYNC_OFF.len()).rposition(|window| window == SYNC_OFF).map_or(0, |at| at + SYNC_OFF.len());
        let drawing = find(&whole[finished..], SYNC_ON).map_or_else(Vec::new, |at| whole.split_off(finished + at));
        (whole, drawing)
    }
}

/// How many bytes at the output's end may begin a synchronized output
/// sequence.
fn cut_off(output: &[u8]) -> usize {
    (1..SYNC_ON.len()).rev().find(|&length| output.ends_with(&SYNC_ON[..length])).unwrap_or(0)
}

/// The links a frame's cells point into, each once.
#[derive(Default)]
struct Links {
    uris: Vec<String>,
}

impl Links {
    /// Where the cell at a column and row of the screen as shown links to.
    fn at(&mut self, screen: &Screen<'static, 'static>, x: u16, y: u32) -> Option<u16> {
        let cell = screen.grid_ref(Point::Viewport(PointCoordinate { x, y })).ok()?;
        let mut uri = vec![0; 2048];
        let written = cell.hyperlink_uri(&mut uri).ok().filter(|written| *written > 0)?;
        let uri = String::from_utf8(uri[..written].to_vec()).ok()?;
        let at = self.uris.iter().position(|known| *known == uri).unwrap_or_else(|| {
            self.uris.push(uri);
            self.uris.len() - 1
        });
        u16::try_from(at).ok()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_splits_where_an_unfinished_screen_begins() {
        let cases = [
            ("a", "a", ""),
            ("a<b>c", "a<b>c", ""),
            ("a<b", "a", "<b"),
            ("a<b>c<d", "a<b>c", "<d"),
            ("a<b<c", "a", "<b<c"),
            ("a>b", "a>b", ""),
        ];
        let bytes = |text: &str| text.replace('<', "\x1b[?2026h").replace('>', "\x1b[?2026l").into_bytes();
        for (output, whole, drawing) in cases {
            assert_eq!(Splitter::default().split(&bytes(output)), (bytes(whole), bytes(drawing)), "{output}");
        }
    }

    #[test]
    fn a_screen_is_shown_whole_wherever_a_read_cuts_the_output() {
        let mut output = b"\x1b[Hone\x1b[?2026h\x1b[Htwo\x1b[?2026l".to_vec();
        output.extend(b"\x1b[?2026h\x1b[Hsix\x1b[?2026l");
        for cut in 0..output.len() {
            let mut screen = Screen::new(Options { cols: 3, rows: 1, max_scrollback: 0 }).unwrap();
            let mut painter = Painter::new().unwrap();
            painter.write(&mut screen, b"\x1b[?2026h\x1b[Hone\x1b[?2026l");
            painter.write(&mut screen, &output[..cut]);
            let shown = painter.frame(&screen).unwrap().lines().join("");
            assert!(["one", "two", "six"].contains(&shown.as_str()), "{shown} at {cut}");
            painter.write(&mut screen, &output[cut..]);
            assert_eq!(painter.frame(&screen).unwrap().lines(), ["six"], "cut at {cut}");
        }
    }
}
