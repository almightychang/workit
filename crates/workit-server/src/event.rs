//! What the event loop thread takes from its inbox, one at a time: a
//! client's request, or the end of work the server started outside that
//! thread.

use tokio::sync::oneshot;
use workit_protocol::{Ask, Reply};

use workit_core::{SandboxId, Workspace};

use crate::sandbox::Run;
use crate::watch::Looked;

pub enum Event {
    /// A client's request: the process that sent it, and where the answer
    /// goes.
    Asked { peer: Option<u32>, ask: Ask, reply: oneshot::Sender<Reply> },
    /// A person was shown a sandbox's screen.
    Seen(SandboxId),
    Ended(Ended),
}

/// Work that ran outside the event loop thread, come to an end.
pub enum Ended {
    /// A sandbox's program.
    Program(Run),
    /// A turn of a sandbox's program.
    Turn(Run),
    /// Deleting a workspace's old folder.
    Deleted(Workspace),
    /// A look at the forge threads Works watch.
    Looked(Looked),
}
