//! The search over every Work: the query a person types, the Works the
//! server last found for it, and the one the cursor is on. It leaves the
//! list it was opened over as it was.

use workit_protocol::Line;

use crate::app::step;

#[derive(Debug, Default, PartialEq)]
pub struct Search {
    pub query: String,
    found: Option<Found>,
    pub selected: Option<String>,
    /// Where the selected Work is among the results, kept for when it leaves.
    row: usize,
}

/// The ids of the Works the server found, and what for.
#[derive(Debug, PartialEq)]
struct Found {
    query: String,
    works: Vec<String>,
}

impl Search {
    /// What to ask the server for; nothing while the query is blank.
    pub fn asks(&self) -> Option<&str> {
        (!self.query.trim().is_empty()).then_some(self.query.as_str())
    }

    /// Whether the results are those of the query as it is now.
    pub fn answered(&self) -> bool {
        self.asks() == self.found.as_ref().map(|found| found.query.as_str())
    }

    /// The Works last found, in the order of `lines`; every Work while none
    /// were.
    pub fn results<'a>(&self, lines: &'a [Line]) -> Vec<&'a Line> {
        let found = |line: &&Line| self.found.as_ref().is_none_or(|found| found.works.contains(&line.id));
        lines.iter().filter(found).collect()
    }

    /// The Work the cursor is on, once the results are the query's.
    pub fn chosen(&self) -> Option<&str> {
        self.selected.as_deref().filter(|_| self.answered())
    }

    /// Adds typed or pasted text, which stays on one line.
    pub fn write(&mut self, text: &str) {
        self.query.extend(text.chars().map(|char| if char.is_control() { ' ' } else { char }));
    }

    pub fn erase(&mut self, lines: &[Line]) {
        self.query.pop();
        if self.asks().is_none() && self.found.take().is_some() {
            self.rewind(lines);
        }
    }

    /// Takes in what the server found, unless it is for a query since
    /// changed; the cursor goes to the top of a new query's results.
    pub fn receive(&mut self, query: String, works: Vec<String>, lines: &[Line]) {
        if self.asks() != Some(&query) {
            return;
        }
        let again = self.answered();
        self.found = Some(Found { query, works });
        if again { self.step(lines, 0) } else { self.rewind(lines) }
    }

    pub fn step(&mut self, lines: &[Line], by: isize) {
        let results = self.results(lines);
        let selected = step(&results, self.selected.as_deref(), self.row, by);
        self.row = results.iter().position(|line| Some(&line.id) == selected.as_ref()).unwrap_or(0);
        self.selected = selected;
    }

    fn rewind(&mut self, lines: &[Line]) {
        (self.selected, self.row) = (None, 0);
        self.step(lines, 0);
    }
}
