//! Codex: how it runs, and its own files.

use std::io;
use std::process::Command;

use serde_json::json;

use crate::{Agent, Connector, Files, Home, Opening, TerminalAgent};

pub(crate) mod protocol;

pub(crate) struct Codex {
    pub program: String,
    pub home: Home,
}

impl Agent for Codex {
    fn program(&self) -> &str {
        &self.program
    }

    fn install_hint(&self) -> &'static str {
        "install Codex: npm install -g @openai/codex"
    }

    fn is_own(&self) -> bool {
        self.home.is_own
    }

    fn login(&self) -> Command {
        self.command(&["login"])
    }

    fn signed_in(&self) -> io::Result<Option<String>> {
        let answer = self.command(&["login", "status"]).output()?;
        let said = [answer.stdout, answer.stderr].concat();
        Ok(answer.status.success().then(|| String::from_utf8_lossy(&said).trim().to_owned()))
    }

    /// None until workit draws a conversation itself: it runs Codex by its
    /// app server, which draws nothing.
    fn on_terminal(self: Box<Self>) -> Option<Box<dyn TerminalAgent>> {
        None
    }

    /// Codex confines what it runs to `folder`, so the commits it makes need
    /// `git` opened, each folder by name: it closes a worktree's own even
    /// where the repository's is open. What goes past that its own reviewer allows or not.
    fn connector(&self, opening: &Opening, folder: &str, git: &[&str]) -> Connector {
        let mut params = json!({
            "cwd": folder,
            "approvalPolicy": "on-request",
            "approvalsReviewer": "auto_review",
            "sandbox": "workspace-write",
            "config": {"sandbox_workspace_write": {"writable_roots": git}},
            "developerInstructions": opening.guide,
        });
        if opening.resumed {
            params["threadId"] = opening.session.to_string().into();
        }
        let method = if opening.resumed { "thread/resume" } else { "thread/start" };
        Connector {
            command_line: vec![self.program.clone(), "app-server".into()],
            protocol: Box::new(protocol::AppServer::new(protocol::Request { method, params })),
            first: opening.first.map(str::to_owned),
        }
    }
}

impl Files for Codex {
    fn home(&self) -> &Home {
        &self.home
    }

    fn home_variable(&self) -> &'static str {
        "CODEX_HOME"
    }

    fn shared_settings(&self) -> &'static [&'static str] {
        &["config.toml", "AGENTS.md", "skills", "rules", "plugins", "hooks.json"]
    }
}
