use chrono::NaiveDate;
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

#[derive(Debug, Clone)]
pub struct Task {
    pub id: TaskId,
    pub title: String,
    pub status: Status,
    pub created: NaiveDate,
    pub updated: NaiveDate,
    pub body: String,
}

impl Task {
    pub fn new(id: TaskId, title: String, today: NaiveDate) -> Task {
        Task {
            id,
            title,
            status: Status::default(),
            created: today,
            updated: today,
            body: String::new(),
        }
    }

    pub fn move_to(&mut self, status: Status, today: NaiveDate) {
        if self.status != status {
            self.status = status;
            self.updated = today;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, d).unwrap()
    }

    #[test]
    fn new_id_uses_only_the_alphabet() {
        let TaskId(chars) = TaskId::new();
        assert!(chars.iter().all(|c| ALPHABET.contains(c)));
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
