//! Claude Code: how it runs, and its own files. An agent in a sandbox cannot
//! keep them all: Claude saves its config by writing a new file beside it and
//! renaming it over, and the sandbox mounts that folder, the home, read-only.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::process::Output;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use workit_core::{Refused, SessionId};

use crate::account::Home;
use crate::reach::Reach;
use crate::{Access, Account, Agent, Connector, Opening, Program};

pub(crate) mod protocol;

/// How long to wait for Claude to let go of its config before giving up.
const LOCK_PATIENCE: Duration = Duration::from_secs(5);

const CONFIG: &str = ".claude.json";

pub(crate) struct Claude;

impl Claude {
    /// Claude Code's config: in its folder when it is given one, and
    /// beside its own.
    fn config(home: &Home) -> PathBuf {
        let folder = &home.folder;
        if home.is_own { folder.with_file_name(CONFIG) } else { folder.join(CONFIG) }
    }

    /// Changes the config and keeps the rest of it, as Claude Code does it.
    fn configure(home: &Home, change: impl FnOnce(&mut Value)) -> io::Result<()> {
        let config = Self::config(home);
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

impl Program for Claude {
    fn install_hint(&self) -> &'static str {
        "install Claude Code: npm install -g @anthropic-ai/claude-code"
    }

    fn own_folder(&self) -> &'static str {
        ".claude"
    }

    fn home_variable(&self) -> &'static str {
        "CLAUDE_CONFIG_DIR"
    }

    fn variables(&self) -> &'static [(&'static str, &'static str)] {
        &[("DISABLE_AUTOUPDATER", "1"), ("CLAUDE_CODE_NO_FLICKER", "1")]
    }

    fn shared_settings(&self) -> &'static [&'static str] {
        &["settings.json", "keybindings.json", "CLAUDE.md", "rules", "skills", "agents", "commands", "hooks", "output-styles", "plugins"]
    }

    fn login(&self) -> &'static [&'static str] {
        &["auth", "login"]
    }

    fn login_status(&self) -> &'static [&'static str] {
        &["auth", "status", "--json"]
    }

    fn who(&self, answer: Output) -> io::Result<Option<String>> {
        let answer: Value = serde_json::from_slice(&answer.stdout)?;
        let who = ["email", "orgName"].into_iter().filter_map(|field| answer[field].as_str()).collect::<Vec<_>>().join(", ");
        Ok((answer["loggedIn"] == true).then_some(who))
    }

    fn writes(&self, home: &Home) -> Vec<PathBuf> {
        let folder = home.folder.clone();
        if home.is_own { vec![folder, Self::config(home)] } else { vec![folder] }
    }

    /// Without it, the first run stops to ask for a theme.
    fn prepare(&self, home: &Home) -> io::Result<()> {
        Self::configure(home, |config| config["hasCompletedOnboarding"] = true.into())
    }

    /// Claude Code trusts a whole repository at once, worktrees and all.
    fn trust(&self, home: &Home, repository: &str) -> io::Result<()> {
        Self::configure(home, |config| config["projects"][repository]["hasTrustDialogAccepted"] = true.into())
    }

    fn agent(&self, account: Account, session: SessionId, reach: Reach) -> Box<dyn Agent> {
        Box::new(ClaudeAgent { account, session, reach })
    }
}

struct ClaudeAgent {
    account: Account,
    session: SessionId,
    reach: Reach,
}

impl ClaudeAgent {
    /// Whether Claude saved the conversation it held in `folder`. It saves
    /// none until a message is sent, and resuming one it never saved fails.
    fn is_saved(&self, folder: &str) -> bool {
        let folder: String = folder.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        self.account.home.folder.join("projects").join(folder).join(format!("{}.jsonl", self.session)).exists()
    }

    /// The words that run Claude Code on the conversation, with a screen or
    /// not, and what it is to read first.
    fn words(&self, opening: &Opening) -> (Vec<String>, Option<String>) {
        let resumed = self.is_saved(opening.folder);
        let how = if resumed { "--resume" } else { "--session-id" };
        let words = [&self.account.program, "--permission-mode", "auto", how, self.session.as_str(), "--append-system-prompt", opening.guide];
        (words.map(str::to_owned).into(), opening.first(resumed).map(str::to_owned))
    }
}

impl Agent for ClaudeAgent {
    fn prepare(&self, repository: &str) -> io::Result<()> {
        self.reach.prepare(repository)
    }

    fn access(&self) -> Access {
        self.reach.access()
    }

    fn interactive_command(&self, opening: &Opening) -> Result<Vec<String>, Refused> {
        let (words, first) = self.words(opening);
        Ok(words.into_iter().chain(first).collect())
    }

    fn connector(&self, opening: &Opening, _: &[&str]) -> Connector {
        let stream_json = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--include-partial-messages", "--permission-prompt-tool", "stdio"];
        let (words, first) = self.words(opening);
        Connector {
            command_line: [words, stream_json.map(str::to_owned).into()].concat(),
            protocol: Box::new(protocol::StreamJson::new(self.session.clone())),
            first,
        }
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

    fn own(home: &Path) -> Home {
        Home { folder: home.join(".claude"), is_own: true }
    }

    #[test]
    fn trusting_keeps_the_rest_of_the_config() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".claude.json");
        fs::write(&config, r#"{"theme":"dark","projects":{"/r":{"allowedTools":["x"]}}}"#).unwrap();
        let own = own(home.path());
        Claude.trust(&own, "/r").unwrap();
        Claude.trust(&own, "/s").unwrap();

        let json: Value = serde_json::from_str(&fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(json["theme"], "dark");
        assert_eq!(json["projects"]["/r"]["allowedTools"][0], "x");
        assert_eq!((&json["projects"]["/r"]["hasTrustDialogAccepted"], &json["projects"]["/s"]["hasTrustDialogAccepted"]), (&Value::Bool(true), &Value::Bool(true)));
        assert!(!home.path().join(".claude.json.lock").exists(), "the lock is let go");
    }

    #[test]
    fn an_account_apart_keeps_its_config_in_its_folder() {
        let folder = tempfile::tempdir().unwrap();
        let apart = Home { folder: folder.path().into(), is_own: false };
        Claude.prepare(&apart).unwrap();
        Claude.trust(&apart, "/r").unwrap();
        let json: Value = serde_json::from_str(&fs::read_to_string(folder.path().join(".claude.json")).unwrap()).unwrap();
        assert_eq!((&json["hasCompletedOnboarding"], &json["projects"]["/r"]["hasTrustDialogAccepted"]), (&Value::Bool(true), &Value::Bool(true)));
    }

    #[test]
    fn a_conversation_goes_on_once_claude_saved_it_and_begins_before() {
        let home = tempfile::tempdir().unwrap();
        let account = Account { name: "claude".parse().unwrap(), harness: crate::Harness::Claude, program: "claude".into(), home: own(home.path()) };
        let agent = Claude.agent(account, "s".into(), Reach { accounts: Vec::new(), own: Vec::new() });
        let opening = Opening { folder: "/a/.b/w1", guide: "guide", first: None, greeting: Some("hello") };
        let words = |how: &str| ["claude", "--permission-mode", "auto", how, "s", "--append-system-prompt", "guide"].map(str::to_owned).to_vec();
        assert_eq!(agent.interactive_command(&opening).unwrap(), [words("--session-id"), vec!["hello".into()]].concat());

        let folder = home.path().join(".claude/projects/-a--b-w1");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("s.jsonl"), "").unwrap();
        assert_eq!(agent.interactive_command(&opening).unwrap(), words("--resume"));
        let given_first = Opening { first: Some("news"), ..opening };
        assert_eq!(agent.interactive_command(&given_first).unwrap(), [words("--resume"), vec!["news".into()]].concat());
    }
}
