//! Calls to the Telegram Bot API (core.telegram.org/bots/api, read 2027-01-02). The bot token
//! is part of every call's address, so no error here ever carries an address or Telegram's own
//! text: only fixed words.
use crate::{never_left, Failure, Request, Sent, Transport};
use serde_json::{json, Value};

/// Telegram's own address.
const BASE: &str = "https://api.telegram.org";
/// What the webhook receives: messages and presses of our buttons.
const UPDATES: [&str; 2] = ["message", "callback_query"];
/// Connections Telegram may open to the webhook at once (it allows 1 to 100).
const AT_ONCE: u32 = 10;

/// The bot behind a token.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Bot {
    pub id: String,
    /// `@name` without the `@`.
    pub username: String,
    pub name: String,
}

/// Why a call other than a send gave no result. Safe to show.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Problem {
    Unreachable(Failure),
    /// Telegram refused the token: wrong, or withdrawn in BotFather.
    Refused,
    /// Telegram asked to wait this many seconds.
    Busy(u64),
    Unexpected,
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreachable(failure) => write!(f, "Telegram could not be reached ({failure})."),
            Self::Refused => f.write_str("Telegram refused this bot token. Check it in BotFather."),
            Self::Busy(_) => f.write_str("Telegram asked to wait. Try again in a minute."),
            Self::Unexpected => f.write_str("Telegram gave an answer that could not be read."),
        }
    }
}

impl std::error::Error for Problem {}

/// Whether `token` has the shape BotFather gives: the bot's number, `:`, then at least 30
/// letters, digits, `_` or `-`. Checked before it is ever put into an address.
#[must_use]
pub fn token_shape(token: &str) -> bool {
    let Some((number, key)) = token.split_once(':') else {
        return false;
    };
    !number.is_empty()
        && number.len() <= 20
        && number.bytes().all(|b| b.is_ascii_digit())
        && (30..=100).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn request(token: &str, method: &str, body: &Value) -> Result<Request, Problem> {
    if !token_shape(token) {
        return Err(Problem::Refused);
    }
    let url =
        url::Url::parse(&format!("{BASE}/bot{token}/{method}")).map_err(|_| Problem::Refused)?;
    Ok(Request {
        url,
        body: serde_json::to_vec(body).map_err(|_| Problem::Unexpected)?,
    })
}

/// What Telegram answered, read: `Ok(result)` or why not.
fn read(status: u16, body: &[u8]) -> Result<Value, Problem> {
    let answer: Value = serde_json::from_slice(body).map_err(|_| Problem::Unexpected)?;
    if status == 200 && answer["ok"] == true {
        return Ok(answer["result"].clone());
    }
    match status {
        401 | 404 => Err(Problem::Refused),
        429 => Err(Problem::Busy(retry_after(&answer))),
        _ => Err(Problem::Unexpected),
    }
}

fn retry_after(answer: &Value) -> u64 {
    answer["parameters"]["retry_after"]
        .as_u64()
        .unwrap_or(5)
        .clamp(1, 3_600)
}

async fn call<T: Transport + ?Sized>(
    net: &T,
    token: &str,
    method: &str,
    body: &Value,
) -> Result<Value, Problem> {
    let answer = net
        .send(request(token, method, body)?)
        .await
        .map_err(Problem::Unreachable)?;
    read(answer.status, &answer.body)
}

/// The bot behind `token` (`getMe`): the test of a token before anything is stored.
pub async fn get_me<T: Transport + ?Sized>(net: &T, token: &str) -> Result<Bot, Problem> {
    let bot = call(net, token, "getMe", &json!({})).await?;
    let id = bot["id"].as_i64().ok_or(Problem::Unexpected)?;
    if bot["is_bot"] != true {
        return Err(Problem::Unexpected);
    }
    let username = bot["username"].as_str().unwrap_or_default();
    let name = bot["first_name"].as_str().unwrap_or(username);
    Ok(Bot {
        id: id.to_string(),
        username: username.chars().take(64).collect(),
        name: name.chars().filter(|c| !c.is_control()).take(64).collect(),
    })
}

/// Point the bot's webhook at `address`, with `secret` sent back in every delivery.
pub async fn set_webhook<T: Transport + ?Sized>(
    net: &T,
    token: &str,
    address: &str,
    secret: &str,
) -> Result<(), Problem> {
    let body = json!({"url": address, "secret_token": secret, "allowed_updates": UPDATES,
        "max_connections": AT_ONCE, "drop_pending_updates": true});
    call(net, token, "setWebhook", &body).await.map(|_| ())
}

/// Take the bot's webhook down, dropping what waits there.
pub async fn delete_webhook<T: Transport + ?Sized>(net: &T, token: &str) -> Result<(), Problem> {
    let body = json!({"drop_pending_updates": true});
    call(net, token, "deleteWebhook", &body).await.map(|_| ())
}

/// Leave a group the bot was added to.
pub async fn leave_chat<T: Transport + ?Sized>(
    net: &T,
    token: &str,
    chat: &str,
) -> Result<(), Problem> {
    call(net, token, "leaveChat", &json!({"chat_id": chat}))
        .await
        .map(|_| ())
}

/// End the spinner of a pressed button.
pub async fn answer_press<T: Transport + ?Sized>(
    net: &T,
    token: &str,
    press: &str,
) -> Result<(), Problem> {
    let body = json!({"callback_query_id": press});
    call(net, token, "answerCallbackQuery", &body)
        .await
        .map(|_| ())
}

/// One button under a message: its label and the data it sends back (at most 64 bytes).
pub struct Button<'a> {
    pub label: &'a str,
    pub data: &'a str,
}

/// Send `text` as plain text (no formatting, so nothing in it is read as markup).
pub async fn send_message<T: Transport + ?Sized>(
    net: &T,
    token: &str,
    chat: &str,
    text: &str,
    buttons: &[Button<'_>],
) -> Sent {
    let mut body = json!({"chat_id": chat, "text": text,
        "link_preview_options": {"is_disabled": true}});
    if !buttons.is_empty() {
        let rows: Vec<Value> = buttons
            .iter()
            .filter(|button| !button.data.is_empty() && button.data.len() <= 64)
            .map(|button| json!([{"text": button.label, "callback_data": button.data}]))
            .collect();
        body["reply_markup"] = json!({"inline_keyboard": rows});
    }
    let Ok(request) = request(token, "sendMessage", &body) else {
        return Sent::Refused("key");
    };
    let answer = match net.send(request).await {
        Ok(answer) => answer,
        Err(failure) if never_left(&failure) => return Sent::NotTaken(30),
        Err(_) => return Sent::Unknown,
    };
    let parsed: Option<Value> = serde_json::from_slice(&answer.body).ok();
    match (answer.status, parsed) {
        (200, Some(read)) if read["ok"] == true => read["result"]["message_id"]
            .as_i64()
            .map_or(Sent::Unknown, |id| Sent::Taken(id.to_string())),
        (429, Some(read)) => Sent::NotTaken(retry_after(&read)),
        (429, None) => Sent::NotTaken(5),
        (401 | 404, _) => Sent::Refused("key"),
        // The person blocked the bot, or the chat is gone.
        (403, _) => Sent::Refused("blocked"),
        (400, _) => Sent::Refused("chat"),
        // A server fault after the call arrived: it may have been sent.
        _ => Sent::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pretend::{Pretend, TOKEN};

    #[test]
    fn only_a_token_of_botfathers_shape_is_used() {
        assert!(token_shape(TOKEN));
        for bad in [
            "",
            "12345",
            concat!("12a45", ":", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
            concat!("12345", ":", "short"),
            concat!("12345", ":", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA/../x"),
            concat!("12345", ":", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA?x=1"),
        ] {
            assert!(!token_shape(bad), "{bad}");
        }
    }

    #[tokio::test]
    async fn a_token_is_tested_and_the_webhook_set_and_taken_down() {
        let net = Pretend::new();
        let bot = get_me(&net, TOKEN).await.unwrap();
        assert_eq!(bot.username, "kitchen_bot");
        assert_eq!(
            get_me(&net, &TOKEN.replace('A', "B")).await,
            Err(Problem::Refused)
        );
        set_webhook(
            &net,
            TOKEN,
            "https://app.example/api/v3/channels/telegram/c1",
            "s3",
        )
        .await
        .unwrap();
        assert_eq!(
            net.webhook().as_deref(),
            Some("https://app.example/api/v3/channels/telegram/c1")
        );
        assert_eq!(net.secret().as_deref(), Some("s3"));
        delete_webhook(&net, TOKEN).await.unwrap();
        assert_eq!(net.webhook(), None);
    }

    #[tokio::test]
    async fn sends_end_as_taken_not_taken_refused_or_unknown() {
        let net = Pretend::new();
        assert_eq!(
            send_message(&net, TOKEN, "42", "Hi", &[]).await,
            Sent::Taken("1".into())
        );
        assert_eq!(net.sent("42"), ["Hi"]);
        net.next_send(429);
        assert_eq!(
            send_message(&net, TOKEN, "42", "a", &[]).await,
            Sent::NotTaken(7)
        );
        net.next_send(403);
        assert_eq!(
            send_message(&net, TOKEN, "42", "a", &[]).await,
            Sent::Refused("blocked")
        );
        net.next_send(500);
        assert_eq!(
            send_message(&net, TOKEN, "42", "a", &[]).await,
            Sent::Unknown
        );
        net.next_failure(Failure::Timeout);
        assert_eq!(
            send_message(&net, TOKEN, "42", "a", &[]).await,
            Sent::Unknown
        );
        net.next_failure(Failure::Connection);
        assert_eq!(
            send_message(&net, TOKEN, "42", "a", &[]).await,
            Sent::Unknown
        );
        net.next_failure(Failure::Address);
        assert_eq!(
            send_message(&net, TOKEN, "42", "a", &[]).await,
            Sent::NotTaken(30)
        );
        assert_eq!(net.sent("42"), ["Hi"]);
    }

    #[tokio::test]
    async fn no_problem_text_names_the_token() {
        let net = Pretend::new();
        net.next_failure(Failure::Timeout);
        let problem = get_me(&net, TOKEN).await.unwrap_err();
        let (number, key) = TOKEN.split_once(':').unwrap();
        for shown in [problem.to_string(), format!("{problem:?}")] {
            assert!(!shown.contains(key) && !shown.contains(number), "{shown}");
        }
    }

    #[tokio::test]
    async fn buttons_carry_their_data() {
        let net = Pretend::new();
        let buttons = [Button {
            label: "Kitchen",
            data: "chat:1",
        }];
        send_message(&net, TOKEN, "42", "Pick", &buttons).await;
        let body = net.last_body("sendMessage").unwrap();
        assert_eq!(
            body["reply_markup"]["inline_keyboard"][0][0]["callback_data"],
            "chat:1"
        );
        assert!(body.get("parse_mode").is_none());
    }
}
