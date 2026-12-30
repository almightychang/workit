//! The status a program reports about itself through OSC 7501, the Program
//! Status Protocol: `ESC ] 7501 ; state=working:app=claude-code ST`. A
//! program asks first whether the terminal listens with `ESC ] 7501 ; ? ST`;
//! Claude Code reports only once answered, Codex reports regardless.

use std::time::Instant;

const START: &[u8] = b"\x1b]7501;";
const QUERY: &[u8] = b"?";
const ANSWER: &[u8] = b"\x1b]7501;?:states=idle,working,done,blocked,error:kinds=permission,question,auth";
/// The protocol caps a whole sequence at 4096 bytes.
const MAX_SEQUENCE: usize = 4096;

pub use workit_protocol::ProgramStatus as Status;

/// What the program last reported, since when, and whether a person has
/// seen its screen since then.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Report {
    pub status: Status,
    pub since: Instant,
    pub seen: bool,
}

impl Report {
    /// The report after the program says `status`: a change starts unseen.
    pub fn heard(last: Option<Report>, status: Option<Status>, now: Instant) -> Option<Report> {
        match (last, status) {
            (Some(last), Some(status)) if last.status == status => Some(last),
            (_, status) => status.map(|status| Report { status, since: now, seen: false }),
        }
    }

    pub fn viewed(self) -> Report {
        Report { seen: true, ..self }
    }
}

/// Whether the program's status going from `last` to `now` ends a turn: it
/// worked, and no longer does.
pub fn ends_turn(last: Option<Status>, now: Option<Status>) -> bool {
    last == Some(Status::Working) && now != Some(Status::Working)
}

/// Finds the protocol's sequences in a program's output, which may split
/// one across reads.
#[derive(Default)]
pub(crate) struct Reader {
    unread: Vec<u8>,
}

pub(crate) enum Heard {
    /// The answer to send back to the program.
    Query(Vec<u8>),
    /// The program's status, or none when it cleared it.
    Report(Option<Status>),
}

impl Reader {
    pub fn read(&mut self, output: &[u8]) -> Vec<Heard> {
        self.unread.extend_from_slice(output);
        let mut heard = Vec::new();
        loop {
            let Some(start) = find(&self.unread, START) else {
                let keep = self.unread.len().saturating_sub(START.len() - 1);
                self.unread.drain(..keep);
                return heard;
            };
            let body = start + START.len();
            let Some((end, terminator)) = terminator(&self.unread[body..]) else {
                let unfinished = self.unread.len() - start > MAX_SEQUENCE;
                self.unread.drain(..if unfinished { self.unread.len() } else { start });
                return heard;
            };
            let payload = &self.unread[body..body + end];
            heard.extend(match payload {
                QUERY => Some(Heard::Query([ANSWER, terminator].concat())),
                _ => report(payload).map(Heard::Report),
            });
            self.unread.drain(..body + end + terminator.len());
        }
    }
}

/// Where the sequence ends, and how: BEL or ST.
fn terminator(body: &[u8]) -> Option<(usize, &'static [u8])> {
    let bel = body.iter().position(|&byte| byte == 0x07).map(|at| (at, b"\x07".as_slice()));
    let st = find(body, b"\x1b\\").map(|at| (at, b"\x1b\\".as_slice()));
    [bel, st].into_iter().flatten().min_by_key(|(at, _)| *at)
}

/// The root status in `key=value` pairs split by `:`; a report about a part
/// of the program, named by `id`, is not the program's.
fn report(payload: &[u8]) -> Option<Option<Status>> {
    let pairs: Vec<(&str, &str)> =
        std::str::from_utf8(payload).ok()?.split(':').filter_map(|pair| pair.split_once('=')).collect();
    if pairs.iter().any(|(key, id)| *key == "id" && !id.is_empty()) {
        return None;
    }
    let state = pairs.iter().find(|(key, _)| *key == "state")?.1;
    Some(Some(match state {
        "idle" => Status::Idle,
        "working" => Status::Working,
        "blocked" => Status::Blocked,
        "done" => Status::Done,
        "error" => Status::Error,
        "clear" => return Some(None),
        _ => return None,
    }))
}

pub(crate) fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|window| window == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn statuses(chunks: &[&[u8]]) -> Vec<Option<Status>> {
        let mut reader = Reader::default();
        let heard = chunks.iter().flat_map(|chunk| reader.read(chunk));
        heard.filter_map(|heard| if let Heard::Report(status) = heard { Some(status) } else { None }).collect()
    }

    #[test]
    fn reports_are_read_across_split_output_and_among_other_bytes() {
        let output = b"spinner\x1b]7501;state=working:app=claude-code\x1b\\more\x1b]7501;state=blocked:kind=question\x07";
        for split in 0..output.len() {
            let (first, second) = output.split_at(split);
            assert_eq!(statuses(&[first, second]), [Some(Status::Working), Some(Status::Blocked)], "split at {split}");
        }
    }

    #[test]
    fn a_turn_ends_when_the_program_stops_working_and_only_then() {
        assert!(ends_turn(Some(Status::Working), Some(Status::Done)));
        assert!(ends_turn(Some(Status::Working), Some(Status::Blocked)), "it asks in the middle of its work");
        assert!(ends_turn(Some(Status::Working), None));
        assert!(!ends_turn(None, Some(Status::Idle)), "a program that starts, or starts again, has said nothing yet");
        assert!(!ends_turn(Some(Status::Done), Some(Status::Blocked)));
        assert!(!ends_turn(Some(Status::Idle), Some(Status::Working)));
    }

    #[test]
    fn a_query_is_answered_with_its_own_terminator() {
        let mut reader = Reader::default();
        let heard = reader.read(b"\x1b]7501;?\x07");
        assert!(matches!(&heard[..], [Heard::Query(answer)] if answer.starts_with(ANSWER) && answer.ends_with(b"\x07")));
    }

    #[test]
    fn clears_are_kept_and_reports_about_a_part_or_unknown_states_are_not() {
        let output = b"\x1b]7501;state=clear\x1b\\\x1b]7501;id=build/test:state=working\x1b\\\x1b]7501;state=sleeping\x1b\\";
        assert_eq!(statuses(&[output]), [None]);
    }
}
