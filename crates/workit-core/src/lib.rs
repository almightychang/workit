//! The functional core: what workit knows, and the rules for changing it.
//! An action changes a `State` or refuses; it does no IO. The server stores
//! what changed and makes the disk and the sandboxes follow.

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
