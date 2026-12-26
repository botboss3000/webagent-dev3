//! What both MCP addresses share: the text a tool answers with, and the tools `check_request` and
//! `cancel_request` as the client sees them.
use serde_json::{json, Value};

/// What a tool answers with.
#[derive(Debug, PartialEq)]
pub(super) struct Said {
    pub text: String,
    pub error: bool,
    /// Blocks of their own after the text, for words that are not the tool's.
    pub more: Vec<String>,
}

impl Said {
    /// The result of `tools/call`.
    pub fn result(&self) -> Value {
        let texts = std::iter::once(&self.text).chain(&self.more);
        let content: Vec<Value> = texts
            .map(|text| json!({"type":"text","text":text}))
            .collect();
        json!({"content":content,"isError":self.error})
    }
}

/// The answer to a `tools/call`.
#[derive(Debug, PartialEq)]
pub(super) enum Reply {
    /// Ordinary text, which every client can read.
    Said(Said),
    /// A result of another kind, for a client that declared it.
    Other(Value),
    /// The parameters fit nothing here.
    Invalid(&'static str),
}

impl From<Said> for Reply {
    fn from(said: Said) -> Self {
        Self::Said(said)
    }
}

pub(super) fn said(text: impl Into<String>) -> Said {
    Said {
        text: text.into(),
        error: false,
        more: Vec::new(),
    }
}

pub(super) fn wrong(text: impl Into<String>) -> Said {
    Said {
        error: true,
        ..said(text)
    }
}

pub(super) fn unknown_request() -> Said {
    wrong("Unknown request_id")
}

pub(super) fn too_many_waiting() -> Said {
    wrong("Too many calls are waiting for an answer. Try again when one of them has finished.")
}

pub(super) fn hints(reads: bool, destructive: bool, repeatable: bool, open: bool) -> Value {
    json!({"readOnlyHint":reads,"destructiveHint":destructive,"idempotentHint":repeatable,
        "openWorldHint":open})
}

/// `cancel_request` and `check_request` for the tool list.
pub(super) fn request_tools() -> [Value; 2] {
    let request_id = json!({"type":"string","description":"The request_id of an earlier answer"});
    [
        json!({"name":"cancel_request","title":"Cancel a request",
         "description":"Stop the agent's work on an earlier request.",
         "inputSchema":{"type":"object","additionalProperties":false,"required":["request_id"],
            "properties":{"request_id":request_id}},
         "annotations":hints(false, true, true, false)}),
        json!({"name":"check_request","title":"Check a request",
         "description":"Get the answer to an earlier request, or how it stands. Waits a while \
            for work that still goes on.",
         "inputSchema":{"type":"object","additionalProperties":false,"required":["request_id"],
            "properties":{
                "request_id":request_id,
                "new_link":{"type":"boolean","description":
                    "Make a new link for the person when they lost the last one"},
                "offset":{"type":"integer","minimum":0,"description":
                    "Where the next part of a long answer begins"}}},
         "annotations":hints(true, false, true, false)}),
    ]
}

/// `offset` and `new_link` of a `check_request`, or what is wrong with them.
pub(super) fn check_arguments(arguments: &Value) -> Result<(usize, bool), Said> {
    let offset = match &arguments["offset"] {
        Value::Null => Some(0),
        offset => offset.as_u64().and_then(|at| usize::try_from(at).ok()),
    };
    let new_link = match &arguments["new_link"] {
        Value::Null => Some(false),
        new_link => new_link.as_bool(),
    };
    offset
        .zip(new_link)
        .ok_or_else(|| wrong("offset must be a whole number from 0, and new_link true or false."))
}
