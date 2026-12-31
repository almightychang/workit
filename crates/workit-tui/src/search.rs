use workit_core::WorkId;
use workit_protocol::Line;

use crate::cursor::Cursor;

#[derive(Debug, Default, PartialEq)]
pub struct Search {
    pub query: String,
    found: Option<Found>,
    pub cursor: Cursor,
}

#[derive(Debug, PartialEq)]
struct Found {
    query: String,
    works: Vec<WorkId>,
}

impl Search {
    pub fn asks(&self) -> Option<&str> {
        (!self.query.trim().is_empty()).then_some(self.query.as_str())
    }

    pub fn answered(&self) -> bool {
        self.asks() == self.found.as_ref().map(|found| found.query.as_str())
    }

    pub fn results<'a>(&self, lines: &'a [Line]) -> Vec<&'a Line> {
        let found = |line: &&Line| self.found.as_ref().is_none_or(|found| found.works.contains(&line.id));
        lines.iter().filter(found).collect()
    }

    pub fn chosen(&self) -> Option<&WorkId> {
        self.cursor.selected.as_ref().filter(|_| self.answered())
    }

    pub fn write(&mut self, text: &str) {
        self.query.extend(text.chars().map(|char| if char.is_control() { ' ' } else { char }));
    }

    pub fn erase(&mut self, lines: &[Line]) {
        self.query.pop();
        if self.asks().is_none() && self.found.take().is_some() {
            self.rewind(lines);
        }
    }

    pub fn receive(&mut self, query: String, works: Vec<WorkId>, lines: &[Line]) {
        if self.asks() != Some(&query) {
            return;
        }
        let again = self.answered();
        self.found = Some(Found { query, works });
        if again { self.step(lines, 0) } else { self.rewind(lines) }
    }

    pub fn step(&mut self, lines: &[Line], by: isize) {
        self.cursor = self.cursor.step(&self.results(lines), by);
    }

    fn rewind(&mut self, lines: &[Line]) {
        self.cursor = Cursor::default();
        self.step(lines, 0);
    }
}
