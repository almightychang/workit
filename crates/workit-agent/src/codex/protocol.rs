//! Codex's app server: JSON-RPC, where either side makes requests.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use workit_core::SessionId;

use crate::connection::{Cause, Effect, Event, Outcome, Progress, Protocol};

pub struct AppServer {
    /// What starts or resumes the conversation.
    opening: Request,
    session: Option<SessionId>,
    /// How many requests it was sent, which number them.
    requests: u64,
    /// The requests it has not answered.
    waiting: BTreeMap<u64, Purpose>,
    turn: Turn,
    asked: BTreeMap<String, Question>,
}

pub struct Request {
    pub method: &'static str,
    pub params: Value,
}

enum Purpose {
    /// Names the client, before the conversation opens.
    Initialize,
    Open,
    Turn,
    Interrupt,
}

enum Turn {
    None,
    /// Asked for, and to be interrupted once it has an id.
    Asked { interrupt: bool },
    Running(String),
}

/// A question of the app server's, by its request's id.
struct Question {
    request: Value,
    /// The permissions it asks for; none if it asks for a decision.
    permissions: Option<Value>,
}

impl AppServer {
    pub fn new(opening: Request) -> AppServer {
        AppServer { opening, session: None, requests: 0, waiting: BTreeMap::new(), turn: Turn::None, asked: BTreeMap::new() }
    }

    fn request(&mut self, purpose: Purpose, method: &str, params: Value) -> Value {
        self.requests += 1;
        self.waiting.insert(self.requests, purpose);
        json!({"id": self.requests, "method": method, "params": params})
    }

    /// The program answered a request.
    fn response(&mut self, message: &Value) -> Vec<Effect> {
        let failed = message.get("error").map(|error| text(&error["message"]));
        let purpose = message["id"].as_u64().and_then(|id| self.waiting.remove(&id));
        match (purpose, failed) {
            (Some(Purpose::Initialize | Purpose::Open), Some(why)) => vec![Effect::Opened(Err(why))],
            (Some(Purpose::Open), None) => match message["result"]["thread"]["id"].as_str() {
                Some(thread) => {
                    self.session = Some(thread.into());
                    vec![Effect::Opened(Ok(thread.into()))]
                }
                None => vec![Effect::Opened(Err("Codex named no conversation".into()))],
            },
            (Some(Purpose::Turn), Some(message)) => {
                self.turn = Turn::None;
                vec![Effect::Emit(Event::TurnEnded(Outcome::Failed { cause: Cause::Other, message }))]
            }
            _ => Vec::new(),
        }
    }

    /// The turn has its id, by which it is interrupted.
    fn turn_started(&mut self, turn: String) -> Vec<Effect> {
        let interrupt = matches!(self.turn, Turn::Asked { interrupt: true });
        self.turn = Turn::Running(turn);
        if interrupt { self.interrupt().into_iter().map(Effect::Send).collect() } else { Vec::new() }
    }

    fn request_received(&mut self, method: &str, message: &Value) -> Vec<Effect> {
        let params = &message["params"];
        let (question, permissions) = match method {
            "item/commandExecution/requestApproval" => (text(&params["command"]), None),
            "item/fileChange/requestApproval" => (params["reason"].as_str().unwrap_or("change files").to_owned(), None),
            "item/permissions/requestApproval" => (params["reason"].as_str().unwrap_or("more permissions").to_owned(), Some(params["permissions"].clone())),
            _ => {
                let refusal = json!({"id": message["id"], "error": {"code": -32601, "message": "workit does not do this"}});
                return vec![Effect::Send(refusal)];
            }
        };
        let id = message["id"].to_string();
        self.asked.insert(id.clone(), Question { request: message["id"].clone(), permissions });
        vec![Effect::Emit(Event::Ask { id, question })]
    }
}

impl Protocol for AppServer {
    fn open(&mut self) -> Vec<Value> {
        let client = json!({"clientInfo": {"name": "workit", "version": env!("CARGO_PKG_VERSION")}});
        let (method, params) = (self.opening.method, self.opening.params.clone());
        vec![self.request(Purpose::Initialize, "initialize", client), json!({"method": "initialized"}), self.request(Purpose::Open, method, params)]
    }

    fn send(&mut self, text: &str) -> Vec<Value> {
        if !matches!(self.turn, Turn::Running(_)) {
            self.turn = Turn::Asked { interrupt: false };
        }
        let params = json!({"threadId": self.session, "input": [{"type": "text", "text": text}]});
        vec![self.request(Purpose::Turn, "turn/start", params)]
    }

    fn answer(&mut self, question: &str, allow: bool) -> Vec<Value> {
        let Some(Question { request, permissions }) = self.asked.remove(question) else { return Vec::new() };
        let result = match permissions {
            Some(permissions) => json!({"permissions": if allow { permissions } else { json!({}) }, "scope": "turn"}),
            None => json!({"decision": if allow { "accept" } else { "decline" }}),
        };
        vec![json!({"id": request, "result": result})]
    }

    fn interrupt(&mut self) -> Vec<Value> {
        match &mut self.turn {
            Turn::None => Vec::new(),
            Turn::Asked { interrupt } => {
                *interrupt = true;
                Vec::new()
            }
            Turn::Running(turn) => {
                let turn = turn.clone();
                let params = json!({"threadId": self.session, "turnId": turn});
                vec![self.request(Purpose::Interrupt, "turn/interrupt", params)]
            }
        }
    }

    /// A subagent's text and tools are left out; its questions are the
    /// person's to answer.
    fn receive(&mut self, message: &Value) -> Vec<Effect> {
        let Some(method) = message["method"].as_str() else { return self.response(message) };
        if message.get("id").is_some() {
            return self.request_received(method, message);
        }
        let params = &message["params"];
        if self.session.as_ref().is_none_or(|session| params["threadId"] != session.to_string()) {
            return Vec::new();
        }
        match method {
            "turn/started" => self.turn_started(text(&params["turn"]["id"])),
            "item/agentMessage/delta" => vec![Effect::Emit(Event::Text { id: text(&params["itemId"]), delta: text(&params["delta"]) })],
            "item/started" | "item/completed" => match title(&params["item"]) {
                Some(title) => vec![Effect::Emit(Event::Tool { id: text(&params["item"]["id"]), title, state: state(method, &params["item"]["status"]) })],
                None => Vec::new(),
            },
            "turn/completed" => {
                self.turn = Turn::None;
                self.asked.clear();
                vec![Effect::Emit(Event::TurnEnded(outcome(&params["turn"])))]
            }
            _ => Vec::new(),
        }
    }
}

/// What the item is on screen; none if it is no use of a tool.
fn title(item: &Value) -> Option<String> {
    match item["type"].as_str()? {
        "commandExecution" => Some(text(&item["command"])),
        "fileChange" => Some(item["changes"].as_array().into_iter().flatten().filter_map(|change| change["path"].as_str()).collect::<Vec<_>>().join(", ")),
        "mcpToolCall" => Some(format!("{}: {}", text(&item["server"]), text(&item["tool"]))),
        "webSearch" => Some(text(&item["query"])),
        _ => None,
    }
}

fn state(method: &str, status: &Value) -> Progress {
    match (method, status.as_str()) {
        ("item/started", _) => Progress::Running,
        (_, Some("failed" | "declined")) => Progress::Failed,
        _ => Progress::Done,
    }
}

fn outcome(turn: &Value) -> Outcome {
    match turn["status"].as_str() {
        Some("completed") => Outcome::Done,
        Some("interrupted") => Outcome::Interrupted,
        _ => Outcome::Failed { cause: cause(&turn["error"]["codexErrorInfo"]), message: text(&turn["error"]["message"]) },
    }
}

/// An error is named by a word, or by an object of that name with the
/// status the model's server answered.
fn cause(error: &Value) -> Cause {
    const UNAUTHORIZED: u64 = 401;
    let answered = |status| error.as_object().is_some_and(|named| named.values().any(|error| error["httpStatusCode"] == status));
    match error.as_str() {
        Some("unauthorized") => Cause::SignedOut,
        Some("usageLimitExceeded" | "apiKeySpendLimitExceeded" | "projectSpendLimitExceeded" | "organizationSpendLimitExceeded") => Cause::LimitReached,
        _ if answered(UNAUTHORIZED) => Cause::SignedOut,
        _ => Cause::Other,
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}
