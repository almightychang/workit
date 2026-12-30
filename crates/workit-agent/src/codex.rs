//! Codex: how it runs, and its own files.

use std::io;
use std::process::Command;

use crate::{Agent, Files, Home, TerminalAgent};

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
