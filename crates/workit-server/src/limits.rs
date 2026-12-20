//! How much of its usage limits the Claude account agents share has used,
//! as claude.ai answers Claude Code's token, asked in the background every
//! few minutes. The endpoint is claude.ai's own and undocumented: an answer
//! in a shape workit does not read is no answer.

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use jiff::Timestamp;
use serde::Deserialize;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::claude::Claude;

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
    claude: Option<Claude>,
    asked_at: Option<Instant>,
    /// The last answer; none before it or when the last ask got none.
    known: Arc<Mutex<Option<Vec<Window>>>>,
}

impl Limits {
    /// Limits of the account whose token `claude` keeps; none known without it.
    pub fn new(claude: Option<Claude>) -> Limits {
        Limits { claude, asked_at: None, known: Arc::default() }
    }

    /// The limits as last answered; asks again in the background once that
    /// is old.
    pub fn read(&mut self) -> Option<Vec<Window>> {
        if let Some(claude) = &self.claude
            && self.asked_at.is_none_or(|at| at.elapsed() >= EVERY)
        {
            self.asked_at = Some(Instant::now());
            let (claude, known) = (claude.clone(), Arc::clone(&self.known));
            thread::spawn(move || {
                let answer = ask(&claude).inspect_err(|why| crate::log!("reading the Claude account's limits: {why}")).ok();
                *known.lock().expect("an ask does not panic holding the limits") = answer;
            });
        }
        self.known.lock().expect("an ask does not panic holding the limits").clone()
    }
}

fn ask(claude: &Claude) -> Result<Vec<Window>, String> {
    let token = claude.token(Timestamp::now()).ok_or("no token that is still good")?;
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
}
