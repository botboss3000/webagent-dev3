//! The two generations of MCP on one address, both without a session
//! (docs/outside-agents/protocols.md, section 3): which one a request speaks, what is wrong with
//! it, and how an answer is written for it.
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};

/// The revision of the current form.
pub(super) const CURRENT: &str = "2026-07-28";
/// The revisions that begin with `initialize`, newest first.
pub(super) const OLDER: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];

pub(super) const PARSE: i64 = -32700;
pub(super) const INVALID_REQUEST: i64 = -32600;
pub(super) const NO_METHOD: i64 = -32601;
pub(super) const INVALID_PARAMS: i64 = -32602;
pub(super) const INTERNAL: i64 = -32603;
const HEADER_MISMATCH: i64 = -32020;
const CAPABILITY: i64 = -32021;
const VERSION: i64 = -32022;

/// The extension under which a long call goes on as a task.
pub(super) const TASKS: &str = "io.modelcontextprotocol/tasks";
const TASK_METHODS: [&str; 3] = ["tasks/get", "tasks/update", "tasks/cancel"];

/// How long a client may keep the tool list and the description of this server.
const KEEP_MS: u64 = 0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Form {
    /// Every request says its version itself, in `_meta` and in headers.
    Current,
    /// The client began with `initialize`; nothing of that is remembered.
    Older,
}

/// What the client can do with a call that takes longer or needs its person. Each request says
/// so anew; the older form counts as neither, because its declaration is not remembered.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct Declared {
    pub tasks: bool,
    /// It can ask its person to open an address.
    pub url: bool,
    /// It can show its person a form.
    pub form: bool,
}

impl Declared {
    fn of(abilities: &Value) -> Self {
        let asks = &abilities["elicitation"];
        Self {
            tasks: abilities["extensions"][TASKS].is_object(),
            url: asks["url"].is_object(),
            // Said without a kind it means forms, the only kind there was at first.
            form: asks["form"].is_object()
                || (asks.is_object() && asks["form"].is_null() && asks["url"].is_null()),
        }
    }
}

/// One request that wants an answer.
#[derive(Debug)]
pub(super) struct Call {
    pub form: Form,
    pub id: Value,
    pub method: String,
    pub params: Value,
    pub declared: Declared,
    /// The name of the agent that answers.
    pub agent: Option<String>,
}

/// A request that is refused as a message, before or instead of doing anything.
#[derive(Debug)]
pub(super) struct Fault {
    /// Left out when the request had none that can be read.
    pub id: Option<Value>,
    pub status: StatusCode,
    pub code: i64,
    pub text: String,
    pub data: Option<Value>,
}

impl Fault {
    pub fn new(id: Option<Value>, code: i64, text: impl Into<String>) -> Self {
        Self {
            id,
            status: StatusCode::BAD_REQUEST,
            code,
            text: text.into(),
            data: None,
        }
    }
}

impl IntoResponse for Fault {
    fn into_response(self) -> Response {
        let body = error(self.id.as_ref(), self.code, &self.text, self.data);
        (self.status, Json(body)).into_response()
    }
}

/// The body of an error answer.
pub(super) fn error(id: Option<&Value>, code: i64, text: &str, data: Option<Value>) -> Value {
    let mut body = json!({"jsonrpc":"2.0","error":{"code":code,"message":text}});
    if let Some(id) = id {
        body["id"] = id.clone();
    }
    if let Some(data) = data {
        body["error"]["data"] = data;
    }
    body
}

/// Read one message; `None` for a notification, which wants no answer.
pub(super) fn read(headers: &HeaderMap, body: &[u8]) -> Result<Option<Call>, Fault> {
    let body: Value = serde_json::from_slice(body)
        .map_err(|_| Fault::new(None, PARSE, "The body is not JSON"))?;
    let id = body.get("id").filter(|id| id.is_string() || is_whole(id));
    let method = body["method"].as_str();
    let params = body.get("params").cloned().unwrap_or_else(|| json!({}));
    let (Some(method), "2.0", true, true) = (
        method,
        body["jsonrpc"].as_str().unwrap_or_default(),
        params.is_object(),
        id.is_some() || body.get("id").is_none(),
    ) else {
        return Err(Fault::new(
            id.cloned(),
            INVALID_REQUEST,
            "The body must be one JSON-RPC 2.0 request or notification",
        ));
    };
    let form = form(headers, method, &params).map_err(|requested| unsupported(id, &requested))?;
    let Some(id) = id else { return Ok(None) };
    let mut declared = Declared::default();
    if form == Form::Current {
        check_current(headers, id, method, &params)?;
        declared = Declared::of(meta(&params, "clientCapabilities"));
        if TASK_METHODS.contains(&method) && !declared.tasks {
            return Err(Fault {
                data: Some(json!({"requiredCapabilities":{"extensions":{TASKS:{}}}})),
                ..Fault::new(
                    Some(id.clone()),
                    CAPABILITY,
                    "Missing required client capability",
                )
            });
        }
    }
    Ok(Some(Call {
        form,
        id: id.clone(),
        method: method.to_owned(),
        params,
        declared,
        agent: None,
    }))
}

fn is_whole(id: &Value) -> bool {
    id.is_i64() || id.is_u64()
}

/// The text of header `name`; one that is not text matches nothing.
fn header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .map(|value| value.to_str().unwrap_or_default())
}

fn meta<'a>(params: &'a Value, name: &str) -> &'a Value {
    &params["_meta"][format!("io.modelcontextprotocol/{name}")]
}

/// The generation the request speaks, or the version nobody here speaks.
fn form(headers: &HeaderMap, method: &str, params: &Value) -> Result<Form, String> {
    let version = header(headers, "mcp-protocol-version");
    if !meta(params, "protocolVersion").is_null() || version == Some(CURRENT) {
        return Ok(Form::Current);
    }
    match version {
        Some(version) if method != "initialize" && !OLDER.contains(&version) => {
            Err(version.to_owned())
        }
        _ => Ok(Form::Older),
    }
}

fn unsupported(id: Option<&Value>, requested: &str) -> Fault {
    Fault {
        data: Some(json!({"supported":[CURRENT],"requested":requested})),
        ..Fault::new(id.cloned(), VERSION, "Unsupported protocol version")
    }
}

/// What the current form asks of every request: its version and abilities in `_meta`, and
/// headers that say the same as the body, because others on the way read only those.
fn check_current(
    headers: &HeaderMap,
    id: &Value,
    method: &str,
    params: &Value,
) -> Result<(), Fault> {
    let fault = |code, text: &str| Fault::new(Some(id.clone()), code, text);
    let version = meta(params, "protocolVersion").as_str();
    let Some(version) = version.filter(|_| meta(params, "clientCapabilities").is_object()) else {
        return Err(fault(
            INVALID_PARAMS,
            "_meta must hold io.modelcontextprotocol/protocolVersion and \
             io.modelcontextprotocol/clientCapabilities",
        ));
    };
    if header(headers, "mcp-protocol-version") != Some(version) {
        return Err(fault(
            HEADER_MISMATCH,
            "Header mismatch: MCP-Protocol-Version is missing or differs from the body",
        ));
    }
    if header(headers, "mcp-method") != Some(method) {
        return Err(fault(
            HEADER_MISMATCH,
            "Header mismatch: Mcp-Method is missing or differs from the body",
        ));
    }
    let named = match method {
        "tools/call" => Some("name"),
        _ => TASK_METHODS.contains(&method).then_some("taskId"),
    };
    if let Some(field) = named {
        let sent = header(headers, "mcp-name").and_then(decoded);
        if sent.is_none() || sent.as_deref() != params[field].as_str() {
            return Err(fault(
                HEADER_MISMATCH,
                "Header mismatch: Mcp-Name is missing or differs from the body",
            ));
        }
    }
    if version != CURRENT {
        return Err(unsupported(Some(id), version));
    }
    Ok(())
}

/// A header value that may be written as `=?base64?...?=`.
fn decoded(value: &str) -> Option<String> {
    let coded = value
        .strip_prefix("=?base64?")
        .and_then(|rest| rest.strip_suffix("?="));
    match coded {
        Some(coded) => String::from_utf8(STANDARD.decode(coded).ok()?).ok(),
        None => Some(value.to_owned()),
    }
}

impl Call {
    /// Who answers: to a client, the agent is the server. The picture is the product's, as
    /// agents have none of their own.
    pub fn server_info(&self) -> Value {
        let name = self
            .agent
            .clone()
            .unwrap_or_else(webagent_configuration::brand::name);
        let icon = format!(
            "{}/web/shared-assets/brand/icon-192.png",
            webagent_configuration::brand::public_origin()
        );
        json!({"name":name,"version":env!("CARGO_PKG_VERSION"),
            "icons":[{"src":icon,"mimeType":"image/png","sizes":["192x192"]}]})
    }

    /// The answer `result`, with what this form adds to every one.
    pub fn result(&self, mut result: Value) -> Response {
        if self.form == Form::Current {
            // An answer that is not the end of its call says so itself.
            if result["resultType"].is_null() {
                result["resultType"] = json!("complete");
            }
            result["_meta"] = json!({"io.modelcontextprotocol/serverInfo":self.server_info()});
        }
        Json(json!({"jsonrpc":"2.0","id":self.id,"result":result})).into_response()
    }

    /// The same for an answer the client may keep for itself a while.
    pub fn lasting(&self, mut result: Value) -> Response {
        if self.form == Form::Current {
            result["ttlMs"] = json!(KEEP_MS);
            result["cacheScope"] = json!("private");
        }
        self.result(result)
    }

    pub fn unknown_method(&self) -> Response {
        let text = match (self.form, self.method.as_str()) {
            (Form::Current, "initialize") => format!(
                "Method not found: version {CURRENT} has no initialize. \
                 It is served for the versions {}.",
                OLDER.join(", ")
            ),
            _ => "Method not found".to_owned(),
        };
        let fault = Fault::new(Some(self.id.clone()), NO_METHOD, text);
        let status = match self.form {
            Form::Current => StatusCode::NOT_FOUND,
            Form::Older => StatusCode::OK,
        };
        Fault { status, ..fault }.into_response()
    }

    /// A call whose parameters fit nothing here.
    pub fn invalid(&self, text: &str) -> Response {
        let fault = Fault::new(Some(self.id.clone()), INVALID_PARAMS, text);
        Fault {
            status: StatusCode::OK,
            ..fault
        }
        .into_response()
    }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
