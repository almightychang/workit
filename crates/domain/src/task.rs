use std::fmt;
use std::str::FromStr;

use jiff::civil::Date;
use rand::RngExt;

use crate::Status;

const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";
const LEN: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TaskId([u8; LEN]);

impl TaskId {
    #[allow(clippy::new_without_default)]
    pub fn new() -> TaskId {
        let mut rng = rand::rng();
        TaskId(std::array::from_fn(|_| ALPHABET[rng.random_range(..ALPHABET.len())]))
    }
}

impl fmt::Display for TaskId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.iter().try_for_each(|&c| fmt::Write::write_char(f, c.into()))
    }
}

#[derive(Debug)]
pub struct InvalidTaskId(String);

impl fmt::Display for InvalidTaskId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "invalid task id: {:?}", self.0)
    }
}

impl std::error::Error for InvalidTaskId {}

impl FromStr for TaskId {
    type Err = InvalidTaskId;

    fn from_str(s: &str) -> Result<TaskId, InvalidTaskId> {
        let chars: [u8; LEN] = s
            .as_bytes()
            .try_into()
            .map_err(|_| InvalidTaskId(s.to_owned()))?;
        if chars.iter().all(|c| ALPHABET.contains(c)) {
            Ok(TaskId(chars))
        } else {
            Err(InvalidTaskId(s.to_owned()))
        }
    }
}

#[derive(Debug, Clone)]
pub struct Task {
    pub id: TaskId,
    pub title: String,
    pub status: Status,
    pub created: Date,
    pub updated: Date,
    pub body: String,
}

impl Task {
    pub fn new(id: TaskId, title: String, today: Date) -> Task {
        Task {
            id,
            title,
            status: Status::default(),
            created: today,
            updated: today,
            body: String::new(),
        }
    }

    pub fn move_to(&mut self, status: Status, today: Date) {
        if self.status != status {
            self.status = status;
            self.updated = today;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(d: i8) -> Date {
        jiff::civil::date(2026, 12, d)
    }

    #[test]
    fn new_id_reads_back_from_its_text() {
        let id = TaskId::new();
        assert_eq!(id.to_string().parse::<TaskId>().unwrap(), id);
    }

    #[test]
    fn id_text_must_be_six_alphabet_characters() {
        for text in ["k3x9p", "k3x9p2a", "k3x9po", "K3X9P2"] {
            assert!(text.parse::<TaskId>().is_err(), "{text}");
        }
    }

    #[test]
    fn moving_to_the_same_status_keeps_updated() {
        let mut task = Task::new(TaskId::new(), "t".into(), day(1));
        task.move_to(Status::Backlog, day(2));
        assert_eq!(task.updated, day(1));
    }

    #[test]
    fn moving_to_another_status_updates() {
        let mut task = Task::new(TaskId::new(), "t".into(), day(1));
        task.move_to(Status::InProgress, day(2));
        assert_eq!((task.status, task.updated), (Status::InProgress, day(2)));
    }
}
