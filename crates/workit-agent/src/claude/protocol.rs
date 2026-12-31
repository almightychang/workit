//! Claude Code's stream-json, as `claude -p` reads and writes it.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use workit_core::SessionId;

use crate::connection::{Cause, Event, Received, Outcome, Progress, Protocol};

pub struct StreamJson {
    session: SessionId,
    /// How many requests it was sent, which number them.
    requests: usize,
    /// The message being written.
    message: String,
    /// What each tool in use is called on screen.
    titles: BTreeMap<String, String>,
    /// What each open question is about, which its answer repeats.
    asked: BTreeMap<String, Value>,
    interrupted: bool,
    /// Why the model could not be reached last, in this turn.
    error: Option<String>,
}

const OPENING: &str = "workit-1";

impl StreamJson {
    pub fn new(session: SessionId) -> StreamJson {
        StreamJson { session, requests: 0, message: String::new(), titles: BTreeMap::new(), asked: BTreeMap::new(), interrupted: false, error: None }
    }

    fn request(&mut self, subtype: &str) -> Vec<Value> {
        self.requests += 1;
        vec![json!({"type": "control_request", "request_id": format!("workit-{}", self.requests), "request": {"subtype": subtype}})]
    }

    fn stream_event(&mut self, event: &Value) -> Received {
        match event["type"].as_str() {
            Some("message_start") => {
                self.message = text(&event["message"]["id"]);
                Received::default()
            }
            Some("content_block_delta") if event["delta"]["type"] == "text_delta" => {
                Event::Text { id: format!("{}/{}", self.message, event["index"]), delta: text(&event["delta"]["text"]) }.into()
            }
            _ => Received::default(),
        }
    }

    fn tools(&mut self, content: &Value) -> Received {
        let blocks = content.as_array().into_iter().flatten();
        let events = blocks.filter_map(|block| match block["type"].as_str()? {
            "tool_use" => {
                let (id, title) = (text(&block["id"]), title(&block["name"], &block["input"]));
                self.titles.insert(id.clone(), title.clone());
                Some(Event::Tool { id, title, state: Progress::Running })
            }
            "tool_result" => {
                let id = text(&block["tool_use_id"]);
                let state = if block["is_error"] == true { Progress::Failed } else { Progress::Done };
                Some(Event::Tool { title: self.titles.remove(&id).unwrap_or_default(), id, state })
            }
            _ => None,
        });
        Received { events: events.collect(), ..Received::default() }
    }

    fn control_request(&mut self, message: &Value) -> Received {
        let (id, request) = (text(&message["request_id"]), &message["request"]);
        if request["subtype"] != "can_use_tool" {
            let refusal = json!({"subtype": "error", "request_id": id, "error": "workit does not do this"});
            return Received { replies: vec![json!({"type": "control_response", "response": refusal})], ..Received::default() };
        }
        self.asked.insert(id.clone(), request["input"].clone());
        Event::Ask { id, question: title(&request["tool_name"], &request["input"]) }.into()
    }

    fn outcome(&self, result: &Value) -> Outcome {
        if self.interrupted {
            return Outcome::Interrupted;
        }
        if result["is_error"] != true {
            return Outcome::Done;
        }
        let cause = match self.error.as_deref() {
            Some("authentication_failed" | "oauth_org_not_allowed") => Cause::SignedOut,
            Some("rate_limit") => Cause::LimitReached,
            _ => Cause::Other,
        };
        let errors = || result["errors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join("\n");
        Outcome::Failed { cause, message: result["result"].as_str().map_or_else(errors, str::to_owned) }
    }
}

impl Protocol for StreamJson {
    fn open(&mut self) -> Vec<Value> {
        self.request("initialize")
    }

    fn send(&mut self, text: &str) -> Vec<Value> {
        (self.interrupted, self.error) = (false, None);
        vec![json!({"type": "user", "message": {"role": "user", "content": text}})]
    }

    fn answer(&mut self, question: &str, allow: bool) -> Vec<Value> {
        let Some(input) = self.asked.remove(question) else { return Vec::new() };
        let verdict = match allow {
            true => json!({"behavior": "allow", "updatedInput": input}),
            false => json!({"behavior": "deny", "message": "The person said no."}),
        };
        vec![json!({"type": "control_response", "response": {"subtype": "success", "request_id": question, "response": verdict}})]
    }

    fn interrupt(&mut self) -> Vec<Value> {
        self.interrupted = true;
        self.request("interrupt")
    }

    /// A subagent's text and tools are left out; its questions are the
    /// person's to answer.
    fn receive(&mut self, message: &Value) -> Received {
        let is_own = message["parent_tool_use_id"].is_null();
        match message["type"].as_str() {
            Some("control_response") if message["response"]["request_id"] == OPENING => {
                let response = &message["response"];
                let opened = if response["subtype"] == "success" { Ok(self.session.clone()) } else { Err(text(&response["error"])) };
                Received { opened: Some(opened), ..Received::default() }
            }
            Some("stream_event") if is_own => self.stream_event(&message["event"]),
            Some("assistant") if is_own => {
                self.error = message["error"].as_str().map(str::to_owned);
                self.tools(&message["message"]["content"])
            }
            Some("user") if is_own => self.tools(&message["message"]["content"]),
            Some("control_request") => self.control_request(message),
            Some("control_cancel_request") => {
                self.asked.remove(&text(&message["request_id"]));
                Received::default()
            }
            Some("result") => {
                let outcome = self.outcome(message);
                self.asked.clear();
                Event::TurnEnded(outcome).into()
            }
            _ => Received::default(),
        }
    }
}

/// A tool and what it is used on, on one line.
fn title(name: &Value, input: &Value) -> String {
    let on = ["command", "file_path", "path", "pattern", "url", "query", "description"].into_iter().find_map(|field| input[field].as_str());
    match on {
        Some(on) => format!("{}: {on}", text(name)),
        None => text(name),
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}
