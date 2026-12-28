//! A form or choice of the chat that the person fills in inside the outside agent itself (form
//! elicitation, docs/outside-agents/protocols.md, section 6.2). It carries no link, so a visitor
//! may have it too. The answer goes the way of one given in the chat and is checked there again;
//! it is stored as given through the outside agent, and approves nothing.
//!
//! Every other request, an approval or a key above all, is answered in the app alone.
use super::links::{self, Action, Answered};
use crate::caller::{Caller, Refusal};
use crate::{ChatPort, OutsideForm};
use anyhow::Result;
use serde_json::{json, Map, Value};
use webagent_host_core::digest;
use webagent_person_requests::requests::{form_row, look_up, State, Waiting, FORM};

/// Characters of the text above the fields that a client shows.
const MESSAGE_CHARS: usize = 4000;
/// The only field of a choice.
const CHOICE: &str = "choice";

/// An open form of the chat.
pub(super) struct Form {
    chat: String,
    id: String,
    revision: u64,
    card: Value,
}

impl Form {
    /// The question as MCP writes it; `None` for a form that needs the app.
    pub fn question(&self) -> Option<Value> {
        question(&self.card)
    }
}

/// The form that `waiting` stands for, while it is open.
pub(super) async fn open(from: &Caller, waiting: &str) -> Result<Option<Form>> {
    let store = &from.app.store;
    let Some(stored) = look_up(store, waiting).await? else {
        return Ok(None);
    };
    if stored.state != State::Waiting || stored.request.kind != FORM {
        return Ok(None);
    }
    let chat = stored.session_id;
    for mut row in store.base_chat_components(&chat).await? {
        let revision = row["revision"].as_u64().unwrap_or_default();
        let id = row["component"]["id"].as_str().unwrap_or_default();
        if form_row(&chat, id, revision) == waiting {
            return Ok(Some(Form {
                id: id.to_owned(),
                revision,
                card: row["component"].take(),
                chat,
            }));
        }
    }
    Ok(None)
}

/// The form that request `id` may show its person now: not after an answer to it, nor after a
/// link for the same.
pub(super) async fn askable(from: &Caller, id: &str, waiting: &Waiting) -> Result<Option<Value>> {
    if waiting.kind != FORM || !links::may_ask(from, id, &waiting.id, &named(&waiting.id)).await? {
        return Ok(None);
    }
    Ok(open(from, &waiting.id)
        .await?
        .and_then(|form| form.question()))
}

/// The name under which a form is remembered, where a link has its digest.
pub(super) fn named(waiting: &str) -> String {
    digest(&json!(["outside-form", waiting]))
}

/// Take what `responses` says to the question request `id` showed last. A filled-in form is
/// answered here; what the app does not take is asked for with the link instead.
pub(super) async fn answer<P: ChatPort>(
    from: &Caller,
    chats: &P,
    id: &str,
    responses: &Value,
) -> Result<Option<Answered>, Refusal> {
    let Some((mut answered, content)) = links::read(from, id, responses).await? else {
        return Ok(None);
    };
    if answered.link == named(&answered.asked) && answered.action == Action::Accept {
        if let Err(text) = fill_in(from, chats, &answered.asked, &content).await? {
            answered.action = Action::Cancel;
            answered.refused = Some(text);
        }
    }
    links::keep(from, id, &answered).await?;
    Ok(Some(answered))
}

/// Answer form `waiting` with `content`; the inner error says why the app did not take it. One
/// that was answered meanwhile stays as it is.
async fn fill_in<P: ChatPort>(
    from: &Caller,
    chats: &P,
    waiting: &str,
    content: &Value,
) -> Result<Result<(), String>, Refusal> {
    let Some(form) = open(from, waiting).await? else {
        return Ok(Ok(()));
    };
    let answer = match answer_of(&form.card, content) {
        Ok(answer) => answer,
        Err(text) => return Ok(Err(text)),
    };
    let filled = OutsideForm {
        id: &form.id,
        revision: form.revision,
        answer: &answer,
    };
    match chats
        .answer_form(&from.app, &from.connection, &form.chat, filled)
        .await
    {
        Ok(()) => Ok(Ok(())),
        Err(error) if error.0.as_u16() < 500 || error.0.as_u16() == 507 => Ok(Err(error.1)),
        Err(error) => Err(Refusal::Failed(error)),
    }
}

/// `text` as one plain line.
fn line(text: &Value) -> String {
    let words: Vec<&str> = text
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    words.join(" ")
}

/// The labels of `options`; `None` when one is empty or stands there twice, so that an answer
/// would not say which was meant.
fn labels<'a>(options: impl Iterator<Item = &'a Value>) -> Option<Vec<&'a str>> {
    let mut labels = Vec::new();
    for option in options {
        let label = option.as_str().filter(|label| !label.trim().is_empty())?;
        if labels.contains(&label) {
            return None;
        }
        labels.push(label);
    }
    (!labels.is_empty()).then_some(labels)
}

/// The field of the form at `position`. Clients may sort the fields by name, so the names count.
fn key(position: usize) -> String {
    format!("q{:02}", position + 1)
}

fn other(key: &str) -> String {
    format!("{key}_other")
}

fn question(card: &Value) -> Option<Value> {
    let data = &card["data"];
    let (title, prompt) = (line(&card["title"]), line(&data["prompt"]));
    let message = match (title.ends_with(['.', '!', '?', ':']), prompt.is_empty()) {
        (_, true) => title,
        (true, _) => format!("{title} {prompt}"),
        (false, _) => format!("{title}: {prompt}"),
    };
    let message: String = message.chars().take(MESSAGE_CHARS).collect();
    let mut fields = Map::new();
    let mut required = Vec::new();
    match card["type"].as_str()? {
        "choice" => {
            let options = data["options"].as_array()?;
            let labels = labels(options.iter().map(|option| &option["label"]))?;
            let field = json!({"type":"string","title":"Your choice","enum":labels});
            fields.insert(CHOICE.to_owned(), field);
            required.push(CHOICE.to_owned());
        }
        "form" => {
            for (position, field) in data["fields"].as_array()?.iter().enumerate() {
                let key = key(position);
                let open = field["other"] == true;
                if field["required"] == true && !open {
                    required.push(key.clone());
                }
                if open {
                    let title = format!("{}: something else", line(&field["label"]));
                    let more = json!({"type":"string","title":title,"maxLength":2000});
                    fields.insert(other(&key), more);
                }
                fields.insert(key, entry(field)?);
            }
        }
        _ => return None,
    }
    let mut schema = json!({"type":"object","properties":fields});
    if !required.is_empty() {
        schema["required"] = json!(required);
    }
    Some(json!({"mode":"form","message":message,"requestedSchema":schema}))
}

/// One field in the types MCP has for forms; `None` for one that takes files.
fn entry(field: &Value) -> Option<Value> {
    if field["attach"] == true {
        return None;
    }
    let options = || labels(field["options"].as_array()?.iter());
    let mut entry = match field["type"].as_str()? {
        "text" => json!({"type":"string","maxLength":2000}),
        "textarea" => json!({"type":"string","maxLength":8000}),
        "email" => json!({"type":"string","format":"email","maxLength":2000}),
        "number" => json!({"type":"number"}),
        "radio" | "select" => json!({"type":"string","enum":options()?}),
        "multi" => {
            let items = json!({"type":"string","enum":options()?});
            let mut entry = json!({"type":"array","items":items});
            if field["required"] == true && field["other"] != true {
                entry["minItems"] = json!(1);
            }
            entry
        }
        _ => return None,
    };
    entry["title"] = json!(line(&field["label"]));
    let hint = line(&field["hint"]);
    if !hint.is_empty() {
        entry["description"] = json!(hint);
    }
    Some(entry)
}

/// `content` as the chat's own answer to `card`, or what is wrong with it.
fn answer_of(card: &Value, content: &Value) -> Result<Value, String> {
    let data = &card["data"];
    if card["type"] == "choice" {
        let mut options = data["options"].as_array().into_iter().flatten();
        let chosen = options
            .find(|option| content[CHOICE].is_string() && option["label"] == content[CHOICE]);
        return match chosen {
            Some(option) => Ok(json!({"option_id":option["id"]})),
            None => Err("Nothing on the list was chosen.".to_owned()),
        };
    }
    let mut values = Map::new();
    for (position, field) in data["fields"].as_array().into_iter().flatten().enumerate() {
        let key = key(position);
        let mut value = match &content[&key] {
            Value::String(text) if text.trim().is_empty() => Value::Null,
            Value::Number(number) => json!(number.to_string()),
            Value::Array(items) if items.is_empty() => Value::Null,
            value => value.clone(),
        };
        let more = content[other(&key)].as_str().unwrap_or_default().trim();
        if field["other"] == true && !more.is_empty() {
            value = match value {
                Value::Array(mut items) => {
                    items.push(json!(more));
                    Value::Array(items)
                }
                _ if field["type"] == "multi" => json!([more]),
                // What they wrote themselves says more than the choice next to it.
                _ => json!(more),
            };
        }
        if !value.is_null() {
            values.insert(field["name"].as_str().unwrap_or_default().to_owned(), value);
        } else if field["required"] == true {
            return Err(format!("\"{}\" is missing.", line(&field["label"])));
        }
    }
    Ok(json!({"values":values}))
}

#[cfg(test)]
#[path = "forms_tests.rs"]
mod tests;
