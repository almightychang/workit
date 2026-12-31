use std::io;

use jiff::Timestamp;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::exchange::Exchange;
use crate::{Account, Limit};

const STREAM_JSON: [&str; 6] = ["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose"];
const LEAVES_NOTHING: [&str; 4] = ["--no-session-persistence", "--strict-mcp-config", "--settings", r#"{"disableAllHooks":true}"#];

pub fn identity(account: &Account) -> io::Result<Option<String>> {
    let status: Value = serde_json::from_slice(&account.command(&["auth", "status", "--json"]).output()?.stdout)?;
    let who = ["email", "orgName"].into_iter().filter_map(|field| status[field].as_str()).collect::<Vec<_>>().join(", ");
    Ok((status["loggedIn"] == true).then_some(who))
}

pub fn limits(account: &Account) -> io::Result<Option<Vec<Limit>>> {
    let mut claude = Exchange::start(account.command(&[&STREAM_JSON[..], &LEAVES_NOTHING].concat()))?;
    claude.send(&json!({"type": "user", "message": {"role": "user", "content": "/usage"}}))?;
    claude.find(reported)?.map(read).transpose()
}

fn reported(message: &Value) -> Option<Option<Value>> {
    match message["type"].as_str()? {
        "assistant" => message.get("usage_report").cloned().map(Some),
        "result" => Some(None),
        _ => None,
    }
}

fn read(report: Value) -> io::Result<Vec<Limit>> {
    let report: Report = serde_json::from_value(report)?;
    let meters = report.rate_limits.and_then(|plan| plan.limits).ok_or(io::Error::other("Claude Code could not get the plan's usage"))?;
    Ok(meters.into_iter().map(Limit::from).collect())
}

#[derive(Deserialize)]
struct Report {
    rate_limits: Option<Plan>,
}

#[derive(Deserialize)]
struct Plan {
    limits: Option<Vec<Meter>>,
}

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

impl From<Meter> for Limit {
    fn from(meter: Meter) -> Limit {
        let span = match meter.kind.as_str() {
            "session" => "5h",
            "weekly_all" | "weekly_scoped" => "7d",
            other => other,
        };
        let model = meter.scope.and_then(|scope| scope.model?.display_name);
        Limit::new(model.as_deref(), span, meter.percent, meter.resets_at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_limit_is_named_by_its_kind_and_the_model_it_is_scoped_to() {
        let report = json!({"session": {}, "rate_limits": {"extra_usage": null, "limits": [
            {"kind": "weekly_all", "group": "weekly", "percent": 82, "resets_at": "2026-12-22T08:00:00+00:00", "scope": null, "severity": "warning"},
            {"kind": "weekly_scoped", "percent": 45, "resets_at": "2026-12-22T08:00:00+00:00", "scope": {"model": {"display_name": "Fable"}, "surface": null}},
            {"kind": "session", "percent": 3, "resets_at": null},
            {"kind": "monthly_spend", "percent": 0}]}});
        let reset: Timestamp = "2026-12-22T08:00:00Z".parse().unwrap();
        assert_eq!(read(report).unwrap(), [
            Limit { name: "7d".into(), used: 82, resets: Some(reset) },
            Limit { name: "Fable 7d".into(), used: 45, resets: Some(reset) },
            Limit { name: "5h".into(), used: 3, resets: None },
            Limit { name: "monthly_spend".into(), used: 0, resets: None },
        ]);
    }

    #[test]
    fn a_session_without_a_plan_has_no_report_and_a_plan_claude_could_not_ask_about_is_an_error() {
        assert_eq!(reported(&json!({"type": "assistant", "message": {}})), None);
        assert_eq!(reported(&json!({"type": "result"})), Some(None));
        assert!(read(json!({"rate_limits": null})).is_err());
        assert!(read(json!({"rate_limits": {"limits": null}})).is_err());
    }
}
