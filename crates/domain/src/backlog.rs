use crate::{Task, TaskId};

#[derive(Debug, Default)]
pub struct Backlog {
    pub tasks: Vec<Task>,
    pub broken: Vec<BrokenTask>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BrokenTask {
    pub id: TaskId,
    pub reason: String,
}
