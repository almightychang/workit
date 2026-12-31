use workit_agent::{Agent, Opening};
use workit_core::{Refused, WorkId};

const GUIDE: &str = include_str!("agent.md");
const START: &str = include_str!("start.md");
const WELCOME: &str = include_str!("welcome.md");
pub const DESK_GUIDE: &str = include_str!("desk.md");

pub fn command(agent: &dyn Agent, work: Option<&WorkId>, no_project: bool, folder: &str, first: Option<&str>) -> Result<Vec<String>, Refused> {
    let (guide, greeting) = match work {
        Some(id) => (GUIDE.replace("{work}", id.as_str()).replace("{branch}", &id.branch()), Some(START.replace("{work}", id.as_str()))),
        None => (DESK_GUIDE.into(), no_project.then(|| WELCOME.into())),
    };
    agent.interactive_command(&Opening { folder, guide: &guide, message: first, greeting: greeting.as_deref() })
}
