//! A pretend Telegram answering in Telegram's own shapes. It records every call, so tests can see
//! what was sent where, and can be told to fail the next call in a chosen way.
use crate::{Answer, Failure, Pending, Request, Transport};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::Mutex;

/// The one token the pretend Telegram takes, built in parts so it never looks like a real one.
pub const TOKEN: &str = concat!("12345", ":", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");

#[derive(Default)]
struct Inner {
    calls: Vec<(String, Value)>,
    webhook: Option<String>,
    secret: Option<String>,
    statuses: VecDeque<u16>,
    failures: VecDeque<Failure>,
    next_id: i64,
}

#[derive(Default)]
pub struct Pretend {
    inner: Mutex<Inner>,
}

impl Pretend {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn with<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        f(&mut self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    /// The next call answers with this status instead.
    pub fn next_send(&self, status: u16) {
        self.with(|inner| inner.statuses.push_back(status));
    }

    /// The next call fails this way, without an answer.
    pub fn next_failure(&self, failure: Failure) {
        self.with(|inner| inner.failures.push_back(failure));
    }

    #[must_use]
    pub fn webhook(&self) -> Option<String> {
        self.with(|inner| inner.webhook.clone())
    }

    #[must_use]
    pub fn secret(&self) -> Option<String> {
        self.with(|inner| inner.secret.clone())
    }

    /// The texts sent to `chat`, in order.
    #[must_use]
    pub fn sent(&self, chat: &str) -> Vec<String> {
        self.with(|inner| {
            inner
                .calls
                .iter()
                .filter(|(method, body)| method == "sendMessage" && body["chat_id"] == chat)
                .filter_map(|(_, body)| {
                    body["_taken"]
                        .as_bool()
                        .filter(|t| *t)
                        .and(body["text"].as_str())
                })
                .map(str::to_owned)
                .collect()
        })
    }

    /// Every call made, method and body.
    #[must_use]
    pub fn calls(&self) -> Vec<(String, Value)> {
        self.with(|inner| inner.calls.clone())
    }

    #[must_use]
    pub fn last_body(&self, method: &str) -> Option<Value> {
        self.with(|inner| {
            inner
                .calls
                .iter()
                .rev()
                .find(|(seen, _)| seen == method)
                .map(|(_, body)| body.clone())
        })
    }

    fn answer(&self, request: &Request) -> Result<Answer, Failure> {
        self.with(|inner| {
            let path = request.url.path().to_owned();
            let mut body: Value = serde_json::from_slice(&request.body).unwrap_or(Value::Null);
            let (bot, method) = path
                .strip_prefix("/bot")
                .and_then(|rest| rest.rsplit_once('/'))
                .unwrap_or(("", ""));
            let method = method.to_owned();
            if let Some(failure) = inner.failures.pop_front() {
                inner.calls.push((method, body));
                return Err(failure);
            }
            let status = inner.statuses.pop_front();
            let reply = |status: u16, value: Value| Answer {
                status,
                body: serde_json::to_vec(&value).unwrap_or_default(),
            };
            if bot != TOKEN {
                inner.calls.push((method, body));
                return Ok(reply(
                    401,
                    json!({"ok":false,"error_code":401,"description":"Unauthorized"}),
                ));
            }
            if let Some(status) = status {
                inner.calls.push((method, body));
                let refusal = json!({"ok":false,"error_code":status,"description":"refused",
                    "parameters":{"retry_after":7}});
                return Ok(reply(status, refusal));
            }
            let result = match method.as_str() {
                "getMe" => json!({"id": 12345, "is_bot": true, "first_name": "Kitchen",
                    "username": "kitchen_bot"}),
                "setWebhook" => {
                    inner.webhook = body["url"].as_str().map(str::to_owned);
                    inner.secret = body["secret_token"].as_str().map(str::to_owned);
                    json!(true)
                }
                "deleteWebhook" => {
                    inner.webhook = None;
                    inner.secret = None;
                    json!(true)
                }
                "sendMessage" => {
                    inner.next_id += 1;
                    body["_taken"] = json!(true);
                    json!({"message_id": inner.next_id, "chat": {"id": body["chat_id"]},
                        "text": body["text"]})
                }
                "leaveChat" | "answerCallbackQuery" => json!(true),
                _ => {
                    inner.calls.push((method, body));
                    return Ok(reply(404, json!({"ok":false,"error_code":404})));
                }
            };
            inner.calls.push((method, body));
            Ok(reply(200, json!({"ok": true, "result": result})))
        })
    }
}

impl Transport for Pretend {
    fn send(&self, request: Request) -> Pending<'_, Result<Answer, Failure>> {
        let answer = self.answer(&request);
        Box::pin(async move { answer })
    }
}
