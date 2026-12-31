use std::collections::BTreeMap;
use std::io;

use jiff::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};
use workit_core::Limit;

use super::protocol;
use crate::exchange::Exchange;
use crate::Account;

pub fn identity(account: &Account) -> io::Result<Option<String>> {
    Ok(name(&AppServer::start(account)?.signed_in()?))
}

pub fn limits(account: &Account) -> io::Result<Option<Vec<Limit>>> {
    let mut server = AppServer::start(account)?;
    if server.signed_in()?["type"] != "chatgpt" {
        return Ok(None);
    }
    read(server.request("account/rateLimits/read", Value::Null)?).map(Some)
}

struct AppServer(Exchange);

impl AppServer {
    fn start(account: &Account) -> io::Result<AppServer> {
        let mut server = AppServer(Exchange::start(account.command(&["app-server"]))?);
        server.answered("initialize", &protocol::handshake("initialize".into()))?;
        Ok(server)
    }

    fn signed_in(&mut self) -> io::Result<Value> {
        Ok(self.request("account/read", json!({}))?["account"].take())
    }

    fn request(&mut self, method: &str, params: Value) -> io::Result<Value> {
        self.answered(method, &[json!({"id": method, "method": method, "params": params})])
    }

    fn answered(&mut self, id: &str, messages: &[Value]) -> io::Result<Value> {
        let mut answer = self.0.ask(messages, |message| (message["id"] == id).then(|| message.clone()))?;
        match answer.get("error") {
            Some(error) => Err(io::Error::other(format!("{id}: {}", error["message"].as_str().unwrap_or("refused")))),
            None => Ok(answer["result"].take()),
        }
    }
}

fn name(account: &Value) -> Option<String> {
    let kind = account["type"].as_str()?;
    let who = ["email", "workspaceName"].into_iter().filter_map(|field| account[field].as_str()).collect::<Vec<_>>().join(", ");
    Some(if who.is_empty() { kind.to_owned() } else { who })
}

fn read(answer: Value) -> io::Result<Vec<Limit>> {
    let usage: Usage = serde_json::from_value(answer)?;
    Ok(usage.rate_limits_by_limit_id.into_values().flat_map(Bucket::limits).collect())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Usage {
    rate_limits_by_limit_id: BTreeMap<String, Bucket>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Bucket {
    limit_name: Option<String>,
    primary: Option<Window>,
    secondary: Option<Window>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Window {
    used_percent: f64,
    window_duration_mins: Option<u64>,
    resets_at: Option<i64>,
}

impl Bucket {
    fn limits(self) -> impl Iterator<Item = Limit> {
        [self.primary, self.secondary].into_iter().flatten().map(move |window| {
            let resets = window.resets_at.and_then(|seconds| Timestamp::from_second(seconds).ok());
            Limit::new(self.limit_name.as_deref(), &span(window.window_duration_mins), window.used_percent, resets)
        })
    }
}

fn span(minutes: Option<u64>) -> String {
    const HOUR: u64 = 60;
    const DAY: u64 = 24 * HOUR;
    match minutes {
        None => "limit".into(),
        Some(minutes) if minutes % DAY == 0 => format!("{}d", minutes / DAY),
        Some(minutes) if minutes % HOUR == 0 => format!("{}h", minutes / HOUR),
        Some(minutes) => format!("{minutes}m"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_window_is_named_by_its_length_and_the_limit_it_is_of() {
        let answer = json!({"rateLimits": {}, "rateLimitsByLimitId": {
            "codex": {"limitId": "codex", "limitName": null, "planType": "team",
                "primary": {"usedPercent": 7, "windowDurationMins": 300, "resetsAt": 1_798_701_850},
                "secondary": {"usedPercent": 2, "windowDurationMins": 10_080, "resetsAt": null}},
            "other": {"limitName": "Spark", "primary": {"usedPercent": 1, "windowDurationMins": 90, "resetsAt": null}, "secondary": null}}});
        assert_eq!(read(answer).unwrap(), [
            Limit { name: "5h".into(), used: 7, resets: Some(Timestamp::from_second(1_798_701_850).unwrap()) },
            Limit { name: "7d".into(), used: 2, resets: None },
            Limit { name: "Spark 90m".into(), used: 1, resets: None },
        ]);
    }

    #[test]
    fn an_account_is_named_by_its_email_and_workspace_or_else_by_how_it_signs_in() {
        assert_eq!(name(&json!({"type": "chatgpt", "email": "a@b.c", "workspaceName": "Team"})).as_deref(), Some("a@b.c, Team"));
        assert_eq!(name(&json!({"type": "chatgpt", "email": "a@b.c", "workspaceName": null})).as_deref(), Some("a@b.c"));
        assert_eq!(name(&json!({"type": "apiKey"})).as_deref(), Some("apiKey"));
        assert_eq!(name(&Value::Null), None);
    }
}
