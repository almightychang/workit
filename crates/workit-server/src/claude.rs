//! Claude Code's own files, which an agent in a sandbox cannot keep: Claude
//! saves its config by writing a new file beside it and renaming it over,
//! and the sandbox mounts that folder, the home, read-only.

use std::fs;
use std::io;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jiff::Timestamp;
use serde_json::Value;
use workit_core::SessionId;

/// How long to wait for Claude to let go of its config before giving up.
const LOCK_PATIENCE: Duration = Duration::from_secs(5);

/// The home whose `.claude.json` and `.claude/` Claude Code uses.
#[derive(Clone)]
pub struct Claude {
    pub home: PathBuf,
}

impl Claude {
    /// Records the repository as trusted, so agents in its worktrees are not
    /// asked again; Claude trusts a whole repository at once.
    pub fn trust(&self, repository: &str) -> io::Result<()> {
        let config = self.home.join(".claude.json");
        let _lock = Lock::take(self.home.join(".claude.json.lock"))?;
        let mut json: Value = match fs::read_to_string(&config) {
            Ok(text) => serde_json::from_str(&text)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => Value::Null,
            Err(error) => return Err(error),
        };
        let trusted = &mut json["projects"][repository]["hasTrustDialogAccepted"];
        if *trusted == Value::Bool(true) {
            return Ok(());
        }
        *trusted = Value::Bool(true);
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let fresh = self.home.join(format!(".claude.json.tmp.workit.{}.{nanos}", std::process::id()));
        fs::write(&fresh, serde_json::to_vec_pretty(&json)?)?;
        fs::rename(&fresh, &config)
    }

    /// The token Claude Code signs in to claude.ai with, while it is good;
    /// refreshing it is Claude Code's own.
    pub fn token(&self, now: Timestamp) -> Option<String> {
        let text = fs::read_to_string(self.home.join(".claude/.credentials.json")).ok()?;
        let json: Value = serde_json::from_str(&text).ok()?;
        let oauth = &json["claudeAiOauth"];
        let expires = Timestamp::from_millisecond(oauth["expiresAt"].as_i64()?).ok()?;
        (expires > now).then(|| oauth["accessToken"].as_str().map(str::to_owned)).flatten()
    }

    /// Whether Claude saved the conversation; it saves none until a message
    /// is sent, and resuming a conversation it never saved fails.
    pub fn has_conversation(&self, workspace: &str, session: &SessionId) -> bool {
        let folder: String = workspace.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
        self.home.join(".claude/projects").join(folder).join(format!("{session}.jsonl")).exists()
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

    #[test]
    fn trusting_keeps_the_rest_of_the_config() {
        let home = tempfile::tempdir().unwrap();
        let config = home.path().join(".claude.json");
        fs::write(&config, r#"{"theme":"dark","projects":{"/r":{"allowedTools":["x"]}}}"#).unwrap();
        let claude = Claude { home: home.path().into() };
        claude.trust("/r").unwrap();
        claude.trust("/s").unwrap();

        let json: Value = serde_json::from_str(&fs::read_to_string(&config).unwrap()).unwrap();
        assert_eq!(json["theme"], "dark");
        assert_eq!(json["projects"]["/r"]["allowedTools"][0], "x");
        assert_eq!((&json["projects"]["/r"]["hasTrustDialogAccepted"], &json["projects"]["/s"]["hasTrustDialogAccepted"]), (&Value::Bool(true), &Value::Bool(true)));
        assert!(!home.path().join(".claude.json.lock").exists(), "the lock is let go");
    }

    #[test]
    fn a_token_is_read_only_while_it_is_good() {
        let home = tempfile::tempdir().unwrap();
        let claude = Claude { home: home.path().into() };
        let now: Timestamp = "2026-12-20T00:00:00Z".parse().unwrap();
        assert_eq!(claude.token(now), None, "Claude Code never signed in");
        fs::create_dir_all(home.path().join(".claude")).unwrap();
        let expires = now.as_millisecond() + 60_000;
        fs::write(home.path().join(".claude/.credentials.json"), format!(r#"{{"claudeAiOauth":{{"accessToken":"t","expiresAt":{expires}}}}}"#)).unwrap();
        assert_eq!(claude.token(now).as_deref(), Some("t"));
        assert_eq!(claude.token(now + jiff::SignedDuration::from_mins(1)), None, "expired");
    }

    #[test]
    fn a_conversation_is_found_where_claude_saves_it() {
        let home = tempfile::tempdir().unwrap();
        let claude = Claude { home: home.path().into() };
        let session = SessionId::new();
        assert!(!claude.has_conversation("/a/.b/w1", &session));
        let folder = home.path().join(".claude/projects/-a--b-w1");
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join(format!("{session}.jsonl")), "").unwrap();
        assert!(claude.has_conversation("/a/.b/w1", &session));
    }
}
