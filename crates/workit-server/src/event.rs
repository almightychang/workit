//! What the event loop thread takes from its inbox, one at a time: a
//! client's request, or the end of work the server started outside that
//! thread.

use tokio::sync::oneshot;
use workit_protocol::{Ask, ProgramStatus, Reply};

use workit_core::{SandboxId, WorkId};

use crate::sandbox::Exit;
use crate::watch::Looked;

pub enum Event {
    /// A client's request: the process that sent it, and where the answer
    /// goes.
    Asked { peer: Option<u32>, ask: Ask, reply: oneshot::Sender<Reply> },
    /// A sandbox's program reported a new status.
    Reported { sandbox: SandboxId, status: ProgramStatus },
    /// A person was shown a sandbox's screen.
    Seen(SandboxId),
    Ended(Ended),
}

/// Work that ran outside the event loop thread, come to an end.
pub enum Ended {
    /// A sandbox's program.
    Program(Exit),
    /// Deleting the folder of a Work's old workspace.
    Deleted(WorkId),
    /// A look at the forge threads Works watch.
    Looked(Looked),
}
