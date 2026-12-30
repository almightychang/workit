//! How much of its usage limits the Claude account agents share has used,
//! as claude.ai answers Claude Code's token, asked in the background every
//! few minutes. The endpoint is claude.ai's own and undocumented: an answer
//! in a shape workit does not read is no answer.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde::Deserialize;
use serde_json::Value;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

const EVERY: Duration = Duration::from_secs(5 * 60);
const USAGE: &str = "https://api.anthropic.com/api/oauth/usage";
const TIMEOUT: Duration = Duration::from_secs(30);

/// A limit as claude.ai answered: what it limits, the percent used, and
/// when it resets.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub name: String,
    pub used: u16,
    pub resets: Option<Timestamp>,
}

pub struct Limits {
    home: PathBuf,
    asked_at: Option<Instant>,
    /// The last answer; none before it or when the last ask got none.
    known: Arc<Mutex<Option<Vec<Window>>>>,
}

impl Limits {
    /// Limits of the account Claude Code is signed in to in this home.
    pub fn new(home: PathBuf) -> Limits {
        Limits { home, asked_at: None, known: Arc::default() }
    }

    /// The limits as last answered; asks again in the background once that
    /// is old.
    pub fn read(&mut self) -> Option<Vec<Window>> {
        if self.asked_at.is_none_or(|at| at.elapsed() >= EVERY) {
            self.asked_at = Some(Instant::now());
            let (home, known) = (self.home.clone(), Arc::clone(&self.known));
            thread::spawn(move || {
                let answer = ask(&home).inspect_err(|why| crate::log!("reading the Claude account's limits: {why}")).ok();
                *known.lock().expect("an ask does not panic holding the limits") = answer;
            });
        }
        self.known.lock().expect("an ask does not panic holding the limits").clone()
    }
}

/// The token Claude Code signs in to claude.ai with, while it is good;
/// refreshing it is Claude Code's own.
fn token(home: &Path, now: Timestamp) -> Option<String> {
    let text = fs::read_to_string(home.join(".claude/.credentials.json")).ok()?;
    let json: Value = serde_json::from_str(&text).ok()?;
    let oauth = &json["claudeAiOauth"];
    let expires = Timestamp::from_millisecond(oauth["expiresAt"].as_i64()?).ok()?;
    (expires > now).then(|| oauth["accessToken"].as_str().map(str::to_owned)).flatten()
}

fn ask(home: &Path) -> Result<Vec<Window>, String> {
    let token = token(home, Timestamp::now()).ok_or("no token that is still good")?;
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
    let config = ureq::Agent::config_builder().tls_config(tls).http_status_as_error(false).user_agent("workit").timeout_global(Some(TIMEOUT)).build();
    let agent: ureq::Agent = config.into();
    let request = agent.get(USAGE).header("Authorization", format!("Bearer {token}")).header("anthropic-beta", "oauth-2025-04-20");
    let mut response = request.call().map_err(|error| error.to_string())?;
    if !response.status().is_success() {
        return Err(format!("claude.ai answered {}", response.status()));
    }
    let answer: Answer = response.body_mut().read_json().map_err(|error| format!("an answer workit does not read: {error}"))?;
    Ok(answer.limits.into_iter().map(Window::from).collect())
}

#[derive(Deserialize)]
struct Answer {
    limits: Vec<Meter>,
}

/// One of the answer's limits, told apart by its `kind`: `session`,
/// `weekly_all`, or `weekly_scoped` to a model.
#[derive(Deserialize)]
struct Meter {
    kind: String,
    percent: f64,
    resets_at: Option<Timestamp>,
    scope: Option<Scope>,
}

#[derive(Deserialize)]
struct Scope {
    model: Option<Model>,
}

#[derive(Deserialize)]
struct Model {
    display_name: Option<String>,
}

impl From<Meter> for Window {
    fn from(meter: Meter) -> Window {
        let span = match meter.kind.as_str() {
            "session" => "5h",
            "weekly_all" | "weekly_scoped" => "7d",
            other => other,
        };
        let model = meter.scope.and_then(|scope| scope.model?.display_name);
        let name = model.map_or_else(|| span.to_owned(), |model| format!("{model} {span}"));
        Window { name, used: meter.percent.round().clamp(0.0, f64::from(u16::MAX)) as u16, resets: meter.resets_at }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_limit_is_named_by_its_kind_and_the_model_it_is_scoped_to() {
        let answer = r#"{"five_hour":null,"limits":[
            {"kind":"weekly_all","group":"weekly","percent":82,"resets_at":"2026-12-22T08:00:00+00:00","scope":null,"percent_precise":81.8},
            {"kind":"weekly_scoped","percent":45,"resets_at":"2026-12-22T08:00:00+00:00","scope":{"model":{"id":null,"display_name":"Fable"},"surface":null}},
            {"kind":"session","percent":3,"resets_at":null},
            {"kind":"monthly_spend","percent":0}]}"#;
        let answer: Answer = serde_json::from_str(answer).unwrap();
        let windows: Vec<Window> = answer.limits.into_iter().map(Window::from).collect();
        let reset: Timestamp = "2026-12-22T08:00:00Z".parse().unwrap();
        assert_eq!(windows, [
            Window { name: "7d".into(), used: 82, resets: Some(reset) },
            Window { name: "Fable 7d".into(), used: 45, resets: Some(reset) },
            Window { name: "5h".into(), used: 3, resets: None },
            Window { name: "monthly_spend".into(), used: 0, resets: None },
        ]);
    }

    #[test]
    fn a_token_is_read_only_while_it_is_good() {
        let home = tempfile::tempdir().unwrap();
        let now: Timestamp = "2026-12-20T00:00:00Z".parse().unwrap();
        assert_eq!(token(home.path(), now), None, "Claude Code never signed in");
        fs::create_dir_all(home.path().join(".claude")).unwrap();
        let expires = now.as_millisecond() + 60_000;
        fs::write(home.path().join(".claude/.credentials.json"), format!(r#"{{"claudeAiOauth":{{"accessToken":"t","expiresAt":{expires}}}}}"#)).unwrap();
        assert_eq!(token(home.path(), now).as_deref(), Some("t"));
        assert_eq!(token(home.path(), now + jiff::SignedDuration::from_mins(1)), None, "expired");
    }
}
