//! What workit last saw of an issue or a pull request on a forge, GitHub
//! or GitLab. A GitLab merge request is a pull request here.

use jiff::Timestamp;

#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub title: String,
    pub state: State,
    pub updated: Timestamp,
    /// What people wrote on it, review comments included.
    pub comments: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Open,
    Closed,
    /// Only a pull request merges.
    Merged,
}
