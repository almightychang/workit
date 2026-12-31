use std::fs;
use std::io;
use std::path::Path;
use std::process::Output;

use serde_json::json;
use workit_core::{Refused, SessionId, refused};

use crate::{Account, Adapter, Agent, Connector, Opening};

pub(crate) mod protocol;

pub(crate) struct Codex;

impl Adapter for Codex {
    fn install_hint(&self) -> &'static str {
        "install Codex: npm install -g @openai/codex"
    }

    fn own_folder(&self) -> &'static str {
        ".codex"
    }

    fn home_variable(&self) -> &'static str {
        "CODEX_HOME"
    }

    fn shared_settings(&self) -> &'static [&'static str] {
        &["config.toml", "AGENTS.md", "skills", "rules", "plugins", "hooks.json"]
    }

    fn login(&self) -> &'static [&'static str] {
        &["login"]
    }

    fn login_status(&self) -> &'static [&'static str] {
        &["login", "status"]
    }

    fn signed_in_as(&self, answer: Output) -> io::Result<Option<String>> {
        let output = [answer.stdout, answer.stderr].concat();
        Ok(answer.status.success().then(|| String::from_utf8_lossy(&output).trim().to_owned()))
    }

    fn agent(&self, account: Account, session: SessionId) -> Box<dyn Agent> {
        Box::new(CodexAgent { account, session })
    }
}

struct CodexAgent {
    account: Account,
    session: SessionId,
}

fn is_saved(sessions: &Path, session: &SessionId) -> bool {
    let ending = format!("-{session}.jsonl");
    let within = |folder: &Path| fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path());
    let days = within(sessions).flat_map(|year| within(&year)).flat_map(|month| within(&month));
    days.flat_map(|day| within(&day)).any(|file| file.to_string_lossy().ends_with(&ending))
}

impl Agent for CodexAgent {
    fn interactive_command(&self, _: &Opening) -> Result<Vec<String>, Refused> {
        Err(refused!("workit cannot show an agent on {} yet", self.account.name))
    }

    fn connector(&self, opening: &Opening, git_folders: &[&str]) -> Connector {
        let resumed = is_saved(&self.account.home.folder().join("sessions"), &self.session);
        let mut params = json!({
            "cwd": opening.folder,
            "approvalPolicy": "on-request",
            "approvalsReviewer": "auto_review",
            "sandbox": "workspace-write",
            "config": {"sandbox_workspace_write": {"writable_roots": git_folders}},
            "developerInstructions": opening.guide,
        });
        if resumed {
            params["threadId"] = self.session.as_str().into();
        }
        let method = if resumed { "thread/resume" } else { "thread/start" };
        Connector {
            command_line: vec![self.account.program.clone(), "app-server".into()],
            protocol: Box::new(protocol::AppServer::new(protocol::Request { method, params })),
            first: opening.first_message(resumed).map(str::to_owned),
        }
    }
}
