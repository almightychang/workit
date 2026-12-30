//! Claude Code: how it runs, and its own files. An agent in a sandbox cannot
//! keep them all: Claude saves its config by writing a new file beside it and
//! renaming it over, and the sandbox mounts that folder, the home, read-only.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use workit_core::SessionId;

use crate::{Agent, Connector, Files, Home, Opening, TerminalAgent};

pub(crate) mod protocol;

/// How long to wait for Claude to let go of its config before giving up.
const LOCK_PATIENCE: Duration = Duration::from_secs(5);

pub(crate) struct Claude {
    pub program: String,
    pub home: Home,
}

impl Claude {
    /// The words that run Claude Code on the conversation, on a terminal or
    /// not.
    fn words(&self, opening: &Opening) -> Vec<String> {
        let how = if opening.resumed { "--resume" } else { "--session-id" };
        let session = opening.session.to_string();
        [&self.program, "--permission-mode", "auto", how, &session, "--append-system-prompt", opening.guide].map(str::to_owned).into()
    }

    /// Claude Code's config: in its folder when it is told of one, and
    /// beside its own.
    fn config(&self) -> PathBuf {
        let folder = &self.home.folder;
        if self.home.is_own { folder.with_file_name(CONFIG) } else { folder.join(CONFIG) }
    }

    /// Changes the config and keeps the rest of it, as Claude Code does it.
    fn configure(&self, change: impl FnOnce(&mut Value)) -> io::Result<()> {
        let config = self.config();
        let beside = |ending: String| config.with_file_name(format!("{CONFIG}{ending}"));
        let _lock = Lock::take(beside(".lock".into()))?;
        let before: Value = match fs::read_to_string(&config) {
            Ok(text) => serde_json::from_str(&text)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Value::Null,
            Err(error) => return Err(error),
        };
        let mut after = before.clone();
        change(&mut after);
        if after == before {
            return Ok(());
        }
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let fresh = beside(format!(".tmp.workit.{}.{nanos}", std::process::id()));
        fs::write(&fresh, serde_json::to_vec_pretty(&after)?)?;
        fs::rename(&fresh, &config)
    }
}

const CONFIG: &str = ".claude.json";

impl Agent for Claude {
    fn program(&self) -> &str {
        &self.program
    }

    fn install_hint(&self) -> &'static str {
        "install Claude Code: npm install -g @anthropic-ai/claude-code"
    }

    fn is_own(&self) -> bool {
        self.home.is_own
    }

    fn login(&self) -> Command {
        self.command(&["auth", "login"])
    }

    fn signed_in(&self) -> io::Result<Option<String>> {
        let answer: Value = serde_json::from_slice(&self.command(&["auth", "status", "--json"]).output()?.stdout)?;
        let who = ["email", "orgName"].into_iter().filter_map(|field| answer[field].as_str()).collect::<Vec<_>>().join(", ");
        Ok((answer["loggedIn"] == true).then_some(who))
    }

    fn on_terminal(self: Box<Self>) -> Option<Box<dyn TerminalAgent>> {
        Some(self)
    }

    fn connector(&self, opening: &Opening, _: &str, _: &[&str]) -> Connector {
        let spoken = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--permission-prompt-tool", "stdio"];
        Connector {
            command_line: [self.words(opening), spoken.map(str::to_owned).into()].concat(),
            protocol: Box::new(protocol::StreamJson::new(opening.session.clone())),
            first: opening.first.map(str::to_owned),
        }
    }
}

impl Files for Claude {
    fn home(&self) -> &Home {
        &self.home
    }

    fn home_variable(&self) -> &'static str {
        "CLAUDE_CONFIG_DIR"
    }

    fn shared_settings(&self) -> &'static [&'static str] {
        &["settings.json", "keybindings.json", "CLAUDE.md", "rules", "skills", "agents", "commands", "hooks", "output-styles", "plugins"]
    }

    fn writes(&self) -> Vec<PathBuf> {
        let folder = self.home.folder.clone();
        if self.home.is_own { vec![folder, self.config()] } else { vec![folder] }
    }

    fn variables(&self) -> &'static [(&'static str, &'static str)] {
        &[("DISABLE_AUTOUPDATER", "1"), ("CLAUDE_CODE_NO_FLICKER", "1")]
    }

    /// Without it, the first run stops to ask for a theme.
    fn prepare(&self) -> io::Result<()> {
        self.configure(|config| config["hasCompletedOnboarding"] = true.into())
    }
}

impl TerminalAgent for Claude {
    fn command_line(&self, opening: &Opening) -> Vec<String> {
        self.words(opening).into_iter().chain(opening.first.map(str::to_owned)).collect()
    }

    /// Claude Code trusts a whole repository at once, worktrees and all.
    fn trust(&self, repository: &str) -> io::Result<()> {
        self.configure(|config| config["projects"][repository]["hasTrustDialogAccepted"] = true.into())
    }

    /// It saves none until a message is sent, and resuming a conversation it
    /// never saved fails.
    fn has_conversation(&self, workspace: &str, session: &SessionId) -> bool {
        let folder: String = workspace.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        self.home.folder.join("projects").join(folder).join(format!("{session}.jsonl")).exists()
    }
}

/// The lock Claude takes around its config: a folder only one process can
/// make.
struct Lock(PathBuf);

impl Lock {
    fn take(path: PathBuf) -> io::Result<Lock> {
        let deadline = Instant::now() + LOCK_PATIENCE;
        loop {
            match fs::create_dir(&path) {
                Ok(()) => return Ok(Lock(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists && Instant::now() < deadline => {
                    thread::sleep(Duration::from_millis(50));
                }
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn own(home: &Path) -> Claude {
        Claude { program: "claude".into(), home: Home { folder: home.join(".claude"), is_own: true } }
    }

    #[test]
    fn trusting_keeps_the_rest_of_the_config() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".claude.json");
        fs::write(&config, r#"{"theme":"dark","projects":{"/r":{"allowedTools":["x"]}}}"#).unwrap();
        let claude = own(home.path());
        claude.trust("/r").unwrap();
        claude.trust("/s").unwrap();

        let json: Value = serde_json::from_str(&fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(json["theme"], "dark");
        assert_eq!(json["projects"]["/r"]["allowedTools"][0], "x");
        assert_eq!((&json["projects"]["/r"]["hasTrustDialogAccepted"], &json["projects"]["/s"]["hasTrustDialogAccepted"]), (&Value::Bool(true), &Value::Bool(true)));
        assert!(!home.path().join(".claude.json.lock").exists(), "the lock is let go");
    }

    #[test]
    fn an_account_apart_keeps_its_config_in_its_folder() {
        let folder = tempfile::tempdir().unwrap();
        let claude = Claude { program: "claude".into(), home: Home { folder: folder.path().into(), is_own: false } };
        claude.prepare().unwrap();
        claude.trust("/r").unwrap();
        let json: Value = serde_json::from_str(&fs::read_to_string(folder.path().join(".claude.json")).unwrap()).unwrap();
        assert_eq!((&json["hasCompletedOnboarding"], &json["projects"]["/r"]["hasTrustDialogAccepted"]), (&Value::Bool(true), &Value::Bool(true)));
    }

    #[test]
    fn a_conversation_is_found_where_claude_saves_it() {
        let home = tempfile::tempdir().unwrap();
        let claude = own(home.path());
        let session = SessionId::new();
        assert!(!claude.has_conversation("/a/.b/w1", &session));
        let folder = home.path().join(".claude/projects/-a--b-w1");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(format!("{session}.jsonl")), "").unwrap();
        assert!(claude.has_conversation("/a/.b/w1", &session));
    }
}
