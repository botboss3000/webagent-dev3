//! What one update from the messaging app says. Only what release 1 uses is read; everything
//! else is [`Incoming::Ignored`], acknowledged and dropped. Text from a sender is never trusted
//! for anything but its words.
use serde_json::Value;

/// Characters of a sender's display name kept at most.
const NAME: usize = 64;
/// Bytes of one message's text taken at most; the rest is cut off.
pub const TEXT: usize = 16 * 1024;

/// Which kind of chat a message came from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Place {
    Private,
    /// A group, supergroup or channel: release 1 answers one line there and leaves.
    Group,
}

/// What kind of content a message has.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Content {
    Text(String),
    /// A picture, voice note, file, sticker, location...: not read in release 1.
    Other,
}

/// One message from a person, as far as it is needed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Message {
    /// The messaging app's own id of this delivery: repeats carry the same one.
    pub update_id: String,
    /// The chat to answer in.
    pub chat_id: String,
    pub place: Place,
    /// The sender's own id.
    pub sender_id: String,
    pub sender_name: String,
    /// The language tag the app gives, such as `pt-br`.
    pub language: Option<String>,
    /// When it was written, in seconds.
    pub sent_at: u64,
    pub content: Content,
}

/// A button of ours pressed in the messaging app.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Press {
    pub update_id: String,
    pub press_id: String,
    pub chat_id: String,
    pub sender_id: String,
    /// The button's own data, as this app made it.
    pub data: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Incoming {
    Message(Message),
    Press(Press),
    /// Taken and dropped: edits, reactions, members joining, a bot's own message...
    Ignored(String),
}

impl Incoming {
    /// The delivery id, the key that makes a repeat harmless.
    #[must_use]
    pub fn update_id(&self) -> &str {
        match self {
            Self::Message(message) => &message.update_id,
            Self::Press(press) => &press.update_id,
            Self::Ignored(id) => id,
        }
    }
}

fn id(value: &Value) -> Option<String> {
    value
        .as_i64()
        .map(|id| id.to_string())
        .or_else(|| value.as_str().map(str::to_owned))
        .filter(|id| !id.is_empty() && id.len() <= 32)
}

/// The first `most` bytes of `text`, not cutting a character.
#[must_use]
pub fn clip(text: &str, most: usize) -> &str {
    if text.len() <= most {
        return text;
    }
    let mut end = most;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Read a Telegram update. `None` when it is no update at all (no `update_id`).
#[must_use]
pub fn telegram(update: &Value) -> Option<Incoming> {
    let update_id = id(&update["update_id"])?;
    if let Some(message) = update.get("message").filter(|m| m.is_object()) {
        return Some(
            telegram_message(update_id.clone(), message).unwrap_or(Incoming::Ignored(update_id)),
        );
    }
    if let Some(press) = update.get("callback_query").filter(|m| m.is_object()) {
        let read = || {
            Some(Incoming::Press(Press {
                update_id: update_id.clone(),
                press_id: press["id"].as_str()?.chars().take(64).collect(),
                chat_id: id(&press["message"]["chat"]["id"])?,
                sender_id: id(&press["from"]["id"])?,
                data: clip(press["data"].as_str()?, 64).to_owned(),
            }))
        };
        return Some(read().unwrap_or(Incoming::Ignored(update_id)));
    }
    Some(Incoming::Ignored(update_id))
}

fn telegram_message(update_id: String, message: &Value) -> Option<Incoming> {
    let from = &message["from"];
    // Messages of bots, also our own echoed back, are never answered.
    if from["is_bot"] == true {
        return None;
    }
    let chat = &message["chat"];
    let place = match chat["type"].as_str()? {
        "private" => Place::Private,
        "group" | "supergroup" | "channel" => Place::Group,
        _ => return None,
    };
    let mut name = from["first_name"].as_str().unwrap_or_default().to_owned();
    if let Some(last) = from["last_name"].as_str() {
        name.push(' ');
        name.push_str(last);
    }
    let name: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(NAME)
        .collect();
    let content = match message["text"].as_str() {
        Some(text) => Content::Text(clip(text, TEXT).to_owned()),
        None => Content::Other,
    };
    Some(Incoming::Message(Message {
        update_id,
        chat_id: id(&chat["id"])?,
        place,
        sender_id: id(&from["id"])?,
        sender_name: name,
        language: from["language_code"]
            .as_str()
            .filter(|tag| tag.len() <= 16)
            .map(str::to_ascii_lowercase),
        sent_at: message["date"].as_u64().unwrap_or(0),
        content,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn private(text: Value) -> Value {
        json!({"update_id": 900, "message": {"message_id": 5, "date": 1_700_000_000,
            "chat": {"id": 42, "type": "private"},
            "from": {"id": 42, "is_bot": false, "first_name": "Ana", "last_name": "Lima",
                     "language_code": "pt-BR"},
            "text": text}})
    }

    #[test]
    fn a_private_text_is_read() {
        let Some(Incoming::Message(message)) = telegram(&private(json!("Hello"))) else {
            panic!("not a message");
        };
        assert_eq!(message.update_id, "900");
        assert_eq!(message.chat_id, "42");
        assert_eq!(message.sender_id, "42");
        assert_eq!(message.sender_name, "Ana Lima");
        assert_eq!(message.language.as_deref(), Some("pt-br"));
        assert_eq!(message.place, Place::Private);
        assert_eq!(message.content, Content::Text("Hello".into()));
    }

    #[test]
    fn groups_pictures_bots_and_other_updates_are_told_apart() {
        let mut group = private(json!("hi"));
        group["message"]["chat"] = json!({"id": -100, "type": "supergroup"});
        let Some(Incoming::Message(message)) = telegram(&group) else {
            panic!()
        };
        assert_eq!(message.place, Place::Group);
        let mut picture = private(json!("x"));
        picture["message"].as_object_mut().unwrap().remove("text");
        picture["message"]["photo"] = json!([{"file_id": "f"}]);
        let Some(Incoming::Message(message)) = telegram(&picture) else {
            panic!()
        };
        assert_eq!(message.content, Content::Other);
        let mut bot = private(json!("x"));
        bot["message"]["from"]["is_bot"] = json!(true);
        assert_eq!(telegram(&bot), Some(Incoming::Ignored("900".into())));
        let edit = json!({"update_id": 901, "edited_message": {}});
        assert_eq!(telegram(&edit), Some(Incoming::Ignored("901".into())));
        assert_eq!(telegram(&json!({"message": {}})), None);
    }

    #[test]
    fn a_long_text_is_cut_on_a_character() {
        let long = "é".repeat(TEXT);
        let Some(Incoming::Message(message)) = telegram(&private(json!(long))) else {
            panic!()
        };
        let Content::Text(text) = message.content else {
            panic!()
        };
        assert!(text.len() <= TEXT && text.chars().all(|c| c == 'é'));
    }

    #[test]
    fn a_button_press_is_read() {
        let press = json!({"update_id": 7, "callback_query": {"id": "q1", "data": "chat:2",
            "from": {"id": 42}, "message": {"chat": {"id": 42}}}});
        assert_eq!(
            telegram(&press),
            Some(Incoming::Press(Press {
                update_id: "7".into(),
                press_id: "q1".into(),
                chat_id: "42".into(),
                sender_id: "42".into(),
                data: "chat:2".into(),
            }))
        );
    }
}
