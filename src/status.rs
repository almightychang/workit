#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Backlog,
    ToDo,
    InProgress,
    InReview,
    Done,
}
