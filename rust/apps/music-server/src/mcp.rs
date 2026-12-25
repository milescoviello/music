use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use serde_json::{Map, Value, json};
use tower::ServiceExt;

use crate::api::{Api, blocking, token_of};
use crate::query::Query;
use crate::reply::{Refused, Reply};

mod arguments;
#[cfg(test)]
mod tests;
mod tools;

use tools::{Asked, TOOLS, Tool};

const INSTRUCTIONS: &str = "The owner's own music: their Navidrome library, every device that plays it (iPhone, \
laptops), the whole listening history since 2019, lyrics, and getting new music from Soulseek.

- \"Play X\" with no device named plays where music is playing now, else on the device used last.
- Tools that delete or remove anything refuse unless confirm=true. ALWAYS ask the user first and only pass \
confirm=true after they say yes in this conversation.
- Ids come from search, get_* and playlists; songs are Subsonic song objects.
- `api` reaches every endpoint of the music API (see GET /openapi.json) and `subsonic` every Subsonic call, for \
anything the named tools do not cover.";

const WITH_A_HANDSHAKE: [&str; 4] = ["2024-11-05", "2025-03-26", "2025-06-18", "2025-11-25"];
const WITHOUT: &str = "2026-07-28";
const VERSION_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const CAPABILITIES_KEY: &str = "io.modelcontextprotocol/clientCapabilities";
const SERVER_KEY: &str = "io.modelcontextprotocol/serverInfo";

const NOT_JSON: i64 = -32700;
const NOT_A_REQUEST: i64 = -32600;
const NO_SUCH_METHOD: i64 = -32601;
const WRONG_PARAMETERS: i64 = -32602;
const HEADERS_DISAGREE: i64 = -32020;
const UNKNOWN_VERSION: i64 = -32022;

const PATIENCE: Duration = Duration::from_secs(60);
const MOST_BYTES: usize = 32 << 20;

struct Failure {
    code: i64,
    message: String,
    data: Value,
}

fn failure(code: i64, message: impl Into<String>) -> Failure {
    Failure {
        code,
        message: message.into(),
        data: Value::Null,
    }
}

impl Failure {
    fn status(&self) -> u16 {
        if self.code == NO_SUCH_METHOD { 404 } else { 400 }
    }

    fn reply(self, status: u16, id: &Value) -> Response {
        let mut error = json!({"code": self.code, "message": self.message});
        if !self.data.is_null() {
            error["data"] = self.data;
        }
        Reply::json(status, &json!({"jsonrpc": "2.0", "id": id, "error": error})).into_response()
    }
}

fn server() -> Value {
    json!({"name": "music", "title": "Music", "version": "2"})
}

fn capabilities() -> Value {
    json!({"tools": {"listChanged": false}})
}

#[derive(Clone)]
struct Caller {
    api: Router,
    token: Arc<str>,
}

impl Caller {
    async fn ask(&self, asked: Asked) -> Result<Value, String> {
        let request = Request::builder()
            .method(asked.method)
            .uri(asked.address)
            .header(header::AUTHORIZATION, format!("Bearer {}", self.token))
            .header(header::CONTENT_TYPE, "application/json");
        let body = asked.body.map_or_else(Body::empty, |body| Body::from(body.to_string()));
        let request = request.body(body).map_err(|e| e.to_string())?;
        let answered = async {
            let response = match self.api.clone().oneshot(request).await {
                Ok(response) => response,
                Err(never) => match never {},
            };
            let status = response.status();
            let body = to_bytes(response.into_body(), MOST_BYTES).await;
            body.map(|body| (status, body)).map_err(|e| e.to_string())
        };
        let answered = tokio::time::timeout(PATIENCE, answered).await;
        let (status, body) = answered.map_err(|_| "no answer in time".to_string())??;
        let answer: Value = serde_json::from_slice(&body).unwrap_or_else(|_| {
            let text: String = String::from_utf8_lossy(&body).chars().take(2000).collect();
            json!({"body": text})
        });
        if status.is_client_error() || status.is_server_error() {
            let why = answer["detail"].as_str().or(answer["error"].as_str());
            let why = why.map_or_else(|| answer.to_string(), String::from);
            return Err(format!("{}: {why}", status.as_u16()));
        }
        Ok(answer)
    }

    async fn call(&self, parameters: &Value) -> Value {
        let name = parameters["name"].as_str().unwrap_or("");
        let said =
            |text: String, is_error: bool| json!({"content": [{"type": "text", "text": text}], "isError": is_error});
        let Some(tool) = TOOLS.iter().find(|tool| tool.name == name) else {
            return said(format!("Unknown tool: {name}"), true);
        };
        let failed = |why: String| said(format!("Error executing tool {name}: {why}"), true);
        let given = parameters["arguments"].as_object().cloned().unwrap_or_default();
        match tool.asked(given) {
            Ok(tools::Next::Ask(asked)) => match self.ask(asked).await {
                Ok(answer) => said(serde_json::to_string_pretty(&answer).unwrap_or_default(), false),
                Err(why) => failed(why),
            },
            Ok(tools::Next::ConfirmFirst(what)) => {
                let text = format!(
                    "Not done: this would {what}. Ask the user whether to go ahead, and only if they say yes call \
                     this again with confirm=true."
                );
                said(text, false)
            }
            Err(why) => failed(why),
        }
    }

    async fn answer(&self, method: &str, parameters: &Value, is_modern: bool) -> Result<Value, Failure> {
        let result = match method {
            "initialize" if !is_modern => {
                let asked = parameters["protocolVersion"].as_str().unwrap_or("");
                let version = WITH_A_HANDSHAKE.into_iter().find(|version| *version == asked);
                json!({"protocolVersion": version.unwrap_or(WITH_A_HANDSHAKE[3]), "capabilities": capabilities(),
                       "serverInfo": server(), "instructions": INSTRUCTIONS})
            }
            "server/discover" if is_modern => {
                json!({"supportedVersions": [WITHOUT], "capabilities": capabilities(), "instructions": INSTRUCTIONS})
            }
            "ping" if !is_modern => json!({}),
            "tools/list" => json!({"tools": TOOLS.iter().map(Tool::listed).collect::<Vec<_>>()}),
            "tools/call" => self.call(parameters).await,
            "resources/list" => json!({"resources": []}),
            "resources/templates/list" => json!({"resourceTemplates": []}),
            "prompts/list" => json!({"prompts": []}),
            _ => {
                let mut missing = failure(NO_SUCH_METHOD, "Method not found");
                missing.data = json!(method);
                return Err(missing);
            }
        };
        Ok(result)
    }
}

/// Since 2026-07-28 there is no handshake: every request says who asks in `_meta`, and its headers
/// repeat the method and name so that a proxy can route it unread.
fn check_modern(headers: &HeaderMap, method: &str, parameters: &Value) -> Result<(), Failure> {
    let meta = &parameters["_meta"];
    if meta.get(VERSION_KEY).is_none() || meta.get(CAPABILITIES_KEY).is_none() {
        let why = format!(
            "params._meta must be an object carrying the required '{VERSION_KEY}' and '{CAPABILITIES_KEY}' envelope keys"
        );
        return Err(failure(WRONG_PARAMETERS, why));
    }
    let version = meta[VERSION_KEY].as_str().unwrap_or("");
    let mut pairs = vec![("mcp-protocol-version", version), ("mcp-method", method)];
    if method == "tools/call" {
        pairs.push(("mcp-name", parameters["name"].as_str().unwrap_or("")));
    }
    for (name, expected) in pairs {
        if headers
            .get(name)
            .is_none_or(|given| given.as_bytes() != expected.as_bytes())
        {
            let why = format!("{name} header does not match the request body");
            return Err(failure(HEADERS_DISAGREE, why));
        }
    }
    if version != WITHOUT {
        let mut unknown = failure(UNKNOWN_VERSION, "Unsupported protocol version");
        unknown.data = json!({"supported": [WITHOUT], "requested": version});
        return Err(unknown);
    }
    Ok(())
}

fn finished(method: &str, result: &mut Map<String, Value>) {
    result.insert("resultType".into(), json!("complete"));
    result.insert("_meta".into(), json!({SERVER_KEY: server()}));
    if method != "tools/call" {
        result.insert("ttlMs".into(), json!(0));
        result.insert("cacheScope".into(), json!("private"));
    }
}

async fn answered(caller: &Caller, headers: &HeaderMap, body: &[u8]) -> Response {
    let message: Value = match serde_json::from_slice(body) {
        Ok(message) => message,
        Err(error) => return failure(NOT_JSON, format!("Parse error: {error}")).reply(400, &Value::Null),
    };
    let is_an_answer = message.get("result").is_some() || message.get("error").is_some();
    let Some(method) = message["method"].as_str() else {
        if is_an_answer {
            return StatusCode::ACCEPTED.into_response();
        }
        return failure(NOT_A_REQUEST, "a JSON-RPC request has a method").reply(400, &Value::Null);
    };
    let Some(id) = message.get("id") else {
        return StatusCode::ACCEPTED.into_response();
    };
    let version = headers
        .get("mcp-protocol-version")
        .and_then(|version| version.to_str().ok());
    let has_a_handshake = version.is_none_or(|version| WITH_A_HANDSHAKE.contains(&version));
    let is_modern = !has_a_handshake && method != "initialize";
    let parameters = &message["params"];
    if is_modern && let Err(failure) = check_modern(headers, method, parameters) {
        return failure.reply(400, id);
    }
    match caller.answer(method, parameters, is_modern).await {
        Ok(mut result) => {
            if let Some(result) = result.as_object_mut().filter(|_| is_modern) {
                finished(method, result);
            }
            Reply::json(200, &json!({"jsonrpc": "2.0", "id": id, "result": result})).into_response()
        }
        Err(failure) => {
            let status = if is_modern { failure.status() } else { 200 };
            failure.reply(status, id)
        }
    }
}

async fn handle(api: Arc<Api>, router: Router, request: Request<Body>) -> Response {
    let (parts, body) = request.into_parts();
    let query = Query::parse(parts.uri.query().unwrap_or(""));
    let token = token_of(&parts.headers, &query);
    let checked = token.clone();
    if let Err(refused) = blocking(move || api.keys.check(checked.as_deref())).await {
        let mut response = Reply::from(refused).into_response();
        let how = header::HeaderValue::from_static("Bearer realm=\"music\"");
        response.headers_mut().insert(header::WWW_AUTHENTICATE, how);
        return response;
    }
    if parts.method != Method::POST {
        let mut response = failure(NOT_A_REQUEST, "Method Not Allowed: there are no sessions").reply(405, &Value::Null);
        let allowed = header::HeaderValue::from_static("POST");
        response.headers_mut().insert(header::ALLOW, allowed);
        return response;
    }
    let Ok(body) = to_bytes(body, MOST_BYTES).await else {
        return Reply::from(Refused::new(413, format!("at most {MOST_BYTES} bytes"))).into_response();
    };
    let caller = Caller {
        api: router,
        token: token.unwrap_or_default().into(),
    };
    answered(&caller, &parts.headers, &body).await
}

pub fn router(api: &Arc<Api>, asked: Router) -> Router {
    let api = api.clone();
    Router::new().route("/mcp", any(move |request: Request<Body>| handle(api, asked, request)))
}
