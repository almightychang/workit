use tokio::sync::oneshot;
use workit_protocol::{Ask, Reply};

use workit_core::{SandboxId, Workspace};

use crate::sandbox::Run;
use crate::watch::Looked;

pub enum Event {
    Asked { peer: Option<u32>, ask: Ask, reply: oneshot::Sender<Reply> },
    Seen(SandboxId),
    Ended(Ended),
}

pub enum Ended {
    Program(Run),
    Turn(Run),
    Deleted(Workspace),
    Looked(Looked),
}
