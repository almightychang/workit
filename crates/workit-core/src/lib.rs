//! The functional core: what workit knows, and the rules that decide what
//! each request does to it. It reads a `State` and answers with a
//! `Decision`; the server stores the decision and carries out its effects.

mod decision;
mod id;
mod refused;
mod relation;
mod relations;
mod state;
mod status;
mod ticket;

pub mod project;
pub mod sandbox;
pub mod session;
pub mod work;
pub mod workspace;

pub(crate) use decision::Draft;
pub use decision::{Decision, Effect, Program, Write};
pub use id::{InvalidId, ProjectId, SandboxId, SessionId, Url, WorkId};
pub use project::{InvalidProjectName, Project, ProjectName};
pub use refused::Refused;
pub use relation::{Relation, RelationKind};
pub use relations::{Problem, Works};
pub use session::Launch;
pub use state::{Session, State};
pub use status::Status;
pub use ticket::Ticket;
pub use work::Actor;
