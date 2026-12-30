//! The cursor a person moves over a list of Works.

use workit_core::WorkId;
use workit_protocol::Line;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Cursor {
    pub selected: Option<WorkId>,
    /// Where the selected Work is in its list, kept for when it leaves.
    row: usize,
}

impl Cursor {
    /// On the Work, or at the top of a list without it.
    pub fn on(work: Option<WorkId>) -> Cursor {
        Cursor { selected: work, row: 0 }
    }

    /// The cursor `by` places on in `list`, staying inside it; at the row it
    /// was on once its Work has left.
    pub fn step(&self, list: &[&Line], by: isize) -> Cursor {
        let row = match list.iter().position(|line| Some(&line.id) == self.selected.as_ref()) {
            Some(at) => at.saturating_add_signed(by),
            None => self.row,
        };
        match list.get(row.min(list.len().saturating_sub(1))) {
            Some(line) => Cursor { selected: Some(line.id.clone()), row: row.min(list.len() - 1) },
            None => Cursor { selected: None, row: self.row },
        }
    }
}
