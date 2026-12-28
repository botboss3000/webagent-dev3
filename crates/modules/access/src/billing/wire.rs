//! Billing protocol 2: one JSON object per line, requests with `id` and `type`, answers with
//! `re` and `ok`, lists cut into pages by their finished bytes. The contract's text and examples
//! are in `docs/billing.md` and `crates/modules/access/tests/billing-protocol-examples.json`.
use serde_json::{json, Map, Value};

pub const VERSION: i64 = 2;
/// The longest line, its line break included.
pub const MAX_LINE_BYTES: usize = 65_536;
/// Lists are filled up to this many bytes of finished line; the rest follows on the next page.
pub const PAGE_BYTES: usize = 48_000;

/// The fields of a message beside `v`, `id`, `type`, `re` and `ok`.
pub type Body = Map<String, Value>;

/// One parsed line.
#[derive(Clone, Debug, PartialEq)]
pub enum Line {
    Request {
        id: String,
        kind: String,
        body: Body,
    },
    Answer {
        re: String,
        answer: Answer,
    },
}

/// What the other side answered.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub ok: bool,
    pub body: Body,
}

impl Answer {
    /// The error code of a refusal; empty for a success or a refusal without one.
    #[must_use]
    pub fn error(&self) -> &str {
        if self.ok {
            return "";
        }
        self.body.get("error").and_then(Value::as_str).unwrap_or("")
    }
}

/// Why a line ends the connection. Only its name is logged, never the content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Close {
    LineTooLong,
    NotUtf8,
    NotJsonObject,
    WrongVersion,
    BadId,
}

impl Close {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::LineTooLong => "line_too_long",
            Self::NotUtf8 => "not_utf8",
            Self::NotJsonObject => "not_json_object",
            Self::WrongVersion => "wrong_version",
            Self::BadId => "bad_id",
        }
    }
}

/// Request ids and the other ids the two programs make: 1 to 64 of `A-Z a-z 0-9 _ -`.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// One line without its line break.
pub fn parse(line: &[u8]) -> Result<Line, Close> {
    match parse_any(line)? {
        (Some(VERSION), line) => line,
        _ => Err(Close::WrongVersion),
    }
}

/// The answer to the greeting, whose version is looked at by the caller: any two versions can
/// tell each other apart instead of only hanging up.
pub fn parse_greeting(line: &[u8]) -> Result<(i64, Line), Close> {
    let (version, line) = parse_any(line)?;
    Ok((version.ok_or(Close::WrongVersion)?, line?))
}

/// The line's version, and the line or what is wrong with its id, type or `ok`.
fn parse_any(line: &[u8]) -> Result<(Option<i64>, Result<Line, Close>), Close> {
    let text = std::str::from_utf8(line).map_err(|_| Close::NotUtf8)?;
    let Ok(Value::Object(mut body)) = serde_json::from_str::<Value>(text) else {
        return Err(Close::NotJsonObject);
    };
    let version = body.remove("v").and_then(|version| version.as_i64());
    Ok((version, parse_body(body)))
}

fn id_of(body: &mut Body, name: &str) -> Result<Option<String>, Close> {
    match body.remove(name) {
        None => Ok(None),
        Some(Value::String(id)) if valid_id(&id) => Ok(Some(id)),
        Some(_) => Err(Close::BadId),
    }
}

fn parse_body(mut body: Body) -> Result<Line, Close> {
    if let Some(re) = id_of(&mut body, "re")? {
        let ok = body
            .remove("ok")
            .and_then(|ok| ok.as_bool())
            .ok_or(Close::BadId)?;
        return Ok(Line::Answer {
            re,
            answer: Answer { ok, body },
        });
    }
    let id = id_of(&mut body, "id")?.ok_or(Close::BadId)?;
    match body.remove("type") {
        Some(Value::String(kind)) if (1..=64).contains(&kind.len()) => {
            Ok(Line::Request { id, kind, body })
        }
        _ => Err(Close::BadId),
    }
}

fn finished(mut message: Value, fields: Value) -> String {
    if let (Value::Object(message), Value::Object(fields)) = (&mut message, fields) {
        message.extend(fields);
    }
    let mut line = message.to_string();
    line.push('\n');
    line
}

/// The line of a request; `None` when it is longer than a line may be.
#[must_use]
pub fn request(id: &str, kind: &str, fields: Value) -> Option<String> {
    let line = finished(json!({"v":VERSION,"id":id,"type":kind}), fields);
    (line.len() <= MAX_LINE_BYTES).then_some(line)
}

/// The line that answers the request `re`.
#[must_use]
pub fn answer(re: &str, answer: Result<Value, Refusal>) -> String {
    match answer {
        Ok(fields) => finished(json!({"v":VERSION,"re":re,"ok":true}), fields),
        Err(refusal) => {
            let fields = match refusal.field {
                Some(field) => json!({"field":field}),
                None => json!({}),
            };
            finished(
                json!({"v":VERSION,"re":re,"ok":false,"error":refusal.code}),
                fields,
            )
        }
    }
}

/// Why a request of billing's is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    /// The first wrong field, for `bad_request`.
    pub field: Option<&'static str>,
}

impl Refusal {
    #[must_use]
    pub const fn new(code: &'static str) -> Self {
        Self { code, field: None }
    }
    /// `bad_request` naming its first wrong field.
    #[must_use]
    pub const fn field(field: &'static str) -> Self {
        Self {
            code: "bad_request",
            field: Some(field),
        }
    }
    /// Storage did not work, and nothing was changed: the same message may come again.
    #[must_use]
    pub const fn unavailable() -> Self {
        Self::new("unavailable")
    }
}

/// How many of `items` fit on one page whose other fields make an answer or request of `empty`
/// bytes. At least one, if there is any.
#[must_use]
pub fn fitting(empty: usize, items: &[Value]) -> usize {
    let mut bytes = empty;
    let mut count = 0;
    for item in items {
        bytes += item.to_string().len() + 1;
        if bytes > PAGE_BYTES && count > 0 {
            break;
        }
        count += 1;
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_read_and_closed_by_the_contracts_names() {
        assert_eq!(
            parse(br#"{"v":2,"id":"a1","type":"x","more":1}"#).unwrap(),
            Line::Request {
                id: "a1".into(),
                kind: "x".into(),
                body: json!({"more":1}).as_object().unwrap().clone(),
            }
        );
        for (line, close) in [
            (&b"\xff\xfe"[..], "not_utf8"),
            (b"[1]", "not_json_object"),
            (br#"{"v":3,"id":"a","type":"x"}"#, "wrong_version"),
            (br#"{"v":2,"re":7,"ok":true}"#, "bad_id"),
            (br#"{"v":2,"re":"a","ok":"yes"}"#, "bad_id"),
            (br#"{"v":2,"id":"a","type":""}"#, "bad_id"),
        ] {
            assert_eq!(parse(line).unwrap_err().name(), close);
        }
        // The greeting's answer may be of any version, but it must have one.
        let (version, line) =
            parse_greeting(br#"{"v":3,"re":"a","ok":false,"error":"protocol_mismatch"}"#).unwrap();
        let Line::Answer { answer, .. } = line else {
            panic!("no answer")
        };
        assert_eq!((version, answer.error()), (3, "protocol_mismatch"));
        assert!(parse_greeting(br#"{"re":"a","ok":true}"#).is_err());
    }

    #[test]
    fn a_page_holds_what_fits_and_at_least_one_item() {
        let item = json!("x".repeat(9_997));
        let items = vec![item; 6];
        assert_eq!(fitting(100, &items), 4);
        assert_eq!(fitting(100, &[json!("x".repeat(60_000))]), 1);
        assert_eq!(fitting(100, &[]), 0);
        assert!(request("a", "x", json!({"text":"x".repeat(65_536)})).is_none());
    }
}
