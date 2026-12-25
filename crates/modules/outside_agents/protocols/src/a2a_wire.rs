//! What A2A 1.0 looks like on the wire: JSON-RPC answers and errors, and a caller's message
//! (docs/outside-agents/protocols.md, sections 7.2, 7.3, 7.6 and 7.7).
use crate::caller::Refusal;
use crate::OutsideFile;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::alphabet::{STANDARD, URL_SAFE};
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::DecodePaddingMode;
use base64::Engine;
use serde_json::{json, Map, Value};
use webagent_files::uploads::{allowed_media, name_ok, normalize_media};
use webagent_host_core::ApiError;

pub(crate) const PARSE_ERROR: i64 = -32700;
pub(crate) const INVALID_REQUEST: i64 = -32600;
pub(crate) const UNKNOWN_METHOD: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL: i64 = -32603;

/// Longest id a caller may send.
const ID_CHARS: usize = 128;
/// Files in one message; each document among them is read once by the isolated reader.
const FILES: usize = 10;

/// Why a request gets no result.
#[derive(Debug)]
pub(crate) enum Fault {
    /// Refused before the method was looked at, or by the rate: the HTTP status says so too.
    Door(Refusal),
    Rpc {
        code: i64,
        text: String,
        data: Value,
    },
}

impl From<Refusal> for Fault {
    fn from(refusal: Refusal) -> Self {
        Self::Door(refusal)
    }
}

impl From<ApiError> for Fault {
    /// A refusal below 500, and "storage full", are written for the reader; the app's own faults
    /// are not told.
    fn from(error: ApiError) -> Self {
        if error.0.is_client_error() || error.0 == StatusCode::INSUFFICIENT_STORAGE {
            return Self::refused(error.1);
        }
        tracing::warn!(status = %error.0, "An A2A request failed");
        Self::Rpc {
            code: INTERNAL,
            text: "The app could not answer. Try again later.".into(),
            data: Value::Null,
        }
    }
}

impl From<anyhow::Error> for Fault {
    fn from(error: anyhow::Error) -> Self {
        ApiError::from(error).into()
    }
}

impl Fault {
    /// A plain JSON-RPC error.
    pub fn plain(code: i64, text: &str) -> Self {
        Self::Rpc {
            code,
            text: text.into(),
            data: Value::Null,
        }
    }

    /// The parameter `field` is not usable.
    pub fn field(field: &str, text: impl Into<String>) -> Self {
        let text = text.into();
        Self::Rpc {
            code: INVALID_PARAMS,
            data: json!([{"@type":"type.googleapis.com/google.rpc.BadRequest",
                "fieldViolations":[{"field":field,"description":text}]}]),
            text,
        }
    }

    fn info(code: i64, text: &str, domain: &str, reason: &str, metadata: Value) -> Self {
        Self::Rpc {
            code,
            text: text.into(),
            data: json!([{"@type":"type.googleapis.com/google.rpc.ErrorInfo",
                "reason":reason,"domain":domain,"metadata":metadata}]),
        }
    }

    /// One of the errors A2A names.
    fn named(code: i64, reason: &str, text: &str) -> Self {
        Self::info(code, text, "a2a-protocol.org", reason, json!({}))
    }

    /// An A2A error code with a reason of this app. `metadata` holds texts only.
    pub fn own(code: i64, reason: &str, text: &str, metadata: Value) -> Self {
        Self::info(code, text, "webagent", reason, metadata)
    }

    /// The app did not take the message, with its own text.
    pub fn refused(text: String) -> Self {
        Self::own(INTERNAL, "REFUSED", &text, json!({}))
    }

    /// The same words for a task of somebody else and for one that never was.
    pub fn unknown_task() -> Self {
        Self::named(-32001, "TASK_NOT_FOUND", "Task not found")
    }

    pub fn unknown_context() -> Self {
        Self::own(-32001, "CONTEXT_NOT_FOUND", "Context not found", json!({}))
    }

    pub fn not_cancelable() -> Self {
        Self::named(-32002, "TASK_NOT_CANCELABLE", "This task has already ended")
    }

    pub fn no_callbacks() -> Self {
        Self::named(
            -32003,
            "PUSH_NOTIFICATION_NOT_SUPPORTED",
            "Push notifications are not supported. Use SendStreamingMessage, SubscribeToTask or \
             GetTask instead.",
        )
    }

    pub fn unsupported(text: &str) -> Self {
        Self::named(-32004, "UNSUPPORTED_OPERATION", text)
    }

    pub fn content(text: &str) -> Self {
        Self::named(-32005, "CONTENT_TYPE_NOT_SUPPORTED", text)
    }

    pub fn version() -> Self {
        Self::named(
            -32009,
            "VERSION_NOT_SUPPORTED",
            "Only A2A 1.0 is served here. Send the header A2A-Version: 1.0.",
        )
    }

    pub fn body(&self, id: &Value) -> Value {
        let (code, text, data) = match self {
            Self::Rpc { code, text, data } => (*code, text.clone(), data.clone()),
            Self::Door(refusal) => {
                let (reason, metadata) = match refusal {
                    // The values of this map are texts.
                    Refusal::TooMany(wait) => (
                        "RATE_LIMITED",
                        json!({"retryAfterSeconds":wait.to_string()}),
                    ),
                    _ => ("REFUSED", json!({})),
                };
                let data = json!([{"@type":"type.googleapis.com/google.rpc.ErrorInfo",
                    "reason":reason,"domain":"webagent","metadata":metadata}]);
                (INTERNAL, refusal.text(), data)
            }
        };
        let mut error = json!({"code":code,"message":text});
        if !data.is_null() {
            error["data"] = data;
        }
        json!({"jsonrpc":"2.0","id":id,"error":error})
    }

    /// The answer to request `id`: status 200 like every JSON-RPC answer, unless the request was
    /// refused at the door.
    pub fn answer(self, id: &Value) -> Response {
        let body = self.body(id);
        match self {
            Self::Door(refusal) => refusal.answer(body),
            Self::Rpc { .. } => Json(body).into_response(),
        }
    }

    /// The answer to a body that is no request.
    pub fn answer_with(self, status: StatusCode) -> Response {
        (status, self.answer(&Value::Null)).into_response()
    }
}

/// The JSON-RPC answer to request `id`.
pub(crate) fn result(id: &Value, result: &Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

/// The text `name` of `from`. As in every ProtoJSON message, an empty one counts as not sent.
pub(crate) fn text<'a>(from: &'a Value, name: &str, at: &str) -> Result<Option<&'a str>, Fault> {
    match &from[name] {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text.as_str()).filter(|text| !text.is_empty())),
        _ => Err(Fault::field(at, "A text is expected")),
    }
}

/// The id `name` of `from`.
pub(crate) fn id<'a>(from: &'a Value, name: &str, at: &str) -> Result<Option<&'a str>, Fault> {
    let found = text(from, name, at)?;
    if found.is_some_and(|id| id.chars().count() > ID_CHARS) {
        return Err(Fault::field(at, format!("At most {ID_CHARS} characters")));
    }
    Ok(found)
}

pub(crate) fn number(from: &Value, name: &str, at: &str) -> Result<Option<i64>, Fault> {
    match &from[name] {
        Value::Null => Ok(None),
        value => value
            .as_i64()
            .map(Some)
            .ok_or_else(|| Fault::field(at, "A whole number is expected")),
    }
}

pub(crate) fn flag(from: &Value, name: &str, at: &str) -> Result<bool, Fault> {
    match &from[name] {
        Value::Null => Ok(false),
        Value::Bool(value) => Ok(*value),
        _ => Err(Fault::field(at, "true or false is expected")),
    }
}

/// Whether `historyLength` asks for the task's own message; there is never more history.
pub(crate) fn history(from: &Value, at: &str) -> Result<bool, Fault> {
    match number(from, "historyLength", at)? {
        Some(length) if length < 0 => Err(Fault::field(at, "Zero or more is expected")),
        length => Ok(length.is_some_and(|length| length > 0)),
    }
}

/// A checked `SendMessage` or `SendStreamingMessage` request.
pub(crate) struct Sent {
    pub message_id: String,
    pub context: Option<String>,
    pub task: Option<String>,
    pub text: String,
    pub files: Vec<OutsideFile>,
    pub immediately: bool,
    pub history: bool,
}

impl Sent {
    pub fn read(params: &Value) -> Result<Self, Fault> {
        let message = &params["message"];
        if !message.is_object() {
            return Err(Fault::field("message", "A message is required"));
        }
        if message["role"] != "ROLE_USER" {
            return Err(Fault::field("message.role", "ROLE_USER is expected"));
        }
        let message_id = id(message, "messageId", "message.messageId")?
            .ok_or_else(|| Fault::field("message.messageId", "An id is required"))?;
        let configuration = &params["configuration"];
        if !configuration.is_null() && !configuration.is_object() {
            return Err(Fault::field("configuration", "An object is expected"));
        }
        if !configuration["taskPushNotificationConfig"].is_null() {
            return Err(Fault::no_callbacks());
        }
        accepts_text(&configuration["acceptedOutputModes"])?;
        let (text, files) = parts(&message["parts"])?;
        Ok(Self {
            message_id: message_id.to_owned(),
            context: id(message, "contextId", "message.contextId")?.map(str::to_owned),
            task: id(message, "taskId", "message.taskId")?.map(str::to_owned),
            text,
            files,
            immediately: flag(
                configuration,
                "returnImmediately",
                "configuration.returnImmediately",
            )?,
            history: history(configuration, "configuration.historyLength")?,
        })
    }
}

/// An answer always has text, so a caller that takes none cannot be served.
fn accepts_text(modes: &Value) -> Result<(), Fault> {
    let modes = match modes {
        Value::Null => return Ok(()),
        Value::Array(modes) => modes,
        _ => {
            let at = "configuration.acceptedOutputModes";
            return Err(Fault::field(at, "A list is expected"));
        }
    };
    let text = |mode: &Value| {
        mode.as_str()
            .map(normalize_media)
            .is_some_and(|mode| matches!(mode.as_str(), "text/plain" | "text/*" | "*/*"))
    };
    if modes.is_empty() || modes.iter().any(text) {
        Ok(())
    } else {
        Err(Fault::content("Answers are text/plain"))
    }
}

/// The message text and the files of `parts`. An address is never fetched: it would let a
/// stranger choose what this app connects to.
fn parts(parts: &Value) -> Result<(String, Vec<OutsideFile>), Fault> {
    let parts = parts
        .as_array()
        .filter(|parts| !parts.is_empty())
        .ok_or_else(|| Fault::field("message.parts", "At least one part is required"))?;
    let mut texts = Vec::new();
    let mut files = Vec::new();
    for (at, part) in parts.iter().enumerate() {
        let wrong = |text: &str| Fault::field(&format!("message.parts[{at}]"), text);
        let part = part
            .as_object()
            .ok_or_else(|| wrong("An object is expected"))?;
        let mut kinds = ["text", "raw", "url", "data"]
            .into_iter()
            .filter(|kind| part.get(*kind).is_some_and(|value| !value.is_null()));
        let (Some(kind), None) = (kinds.next(), kinds.next()) else {
            return Err(wrong("Exactly one of text, raw, url and data is expected"));
        };
        match (kind, &part[kind]) {
            ("text", Value::String(text)) => texts.push(text.clone()),
            ("data", data) => texts.push(format!("Data from the caller:\n{data}")),
            ("raw", Value::String(raw)) => {
                if files.len() == FILES {
                    return Err(wrong(&format!("At most {FILES} files in one message")));
                }
                files.push(file(part, raw, at, &wrong)?);
            }
            ("url", _) => {
                let text = "Send the file's bytes; addresses are not fetched.";
                return Err(Fault::content(text));
            }
            _ => return Err(wrong("A text is expected")),
        }
    }
    let text = texts.join("\n\n");
    if text.trim().is_empty() && files.is_empty() {
        return Err(Fault::field("message.parts", "The message is empty"));
    }
    Ok((text, files))
}

fn file(
    part: &Map<String, Value>,
    raw: &str,
    at: usize,
    wrong: &impl Fn(&str) -> Fault,
) -> Result<OutsideFile, Fault> {
    let field = |name: &str| match part.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str()).filter(|text| !text.is_empty())),
        Some(_) => Err(wrong("filename and mediaType are texts")),
    };
    let media_type = field("mediaType")?.map(normalize_media).unwrap_or_default();
    if !allowed_media(&media_type) {
        let text = "Files of this type are not taken. Name the type of a file in mediaType.";
        return Err(Fault::content(text));
    }
    let name = field("filename")?.map_or_else(|| format!("file-{}", at + 1), str::to_owned);
    if !name_ok(&name) {
        return Err(wrong("The file name is not usable"));
    }
    let bytes = decode(raw).ok_or_else(|| wrong("raw holds the file's bytes as Base64"))?;
    if bytes.is_empty() {
        return Err(wrong("The file is empty"));
    }
    Ok(OutsideFile {
        name,
        media_type,
        data: base64::engine::general_purpose::STANDARD.encode(bytes),
    })
}

/// ProtoJSON takes both Base64 alphabets, with or without padding.
fn decode(raw: &str) -> Option<Vec<u8>> {
    let any = GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent);
    let alphabet = if raw.contains(['-', '_']) {
        &URL_SAFE
    } else {
        &STANDARD
    };
    GeneralPurpose::new(alphabet, any).decode(raw).ok()
}

#[cfg(test)]
#[path = "a2a_wire_tests.rs"]
mod tests;
