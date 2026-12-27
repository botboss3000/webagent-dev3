//! Measures one call to a Model catalog model, from the moment it is sent until its last holder
//! lets go, and hands the finished record to the app's [`Recorder`]. Nothing here waits, touches
//! a database or keeps text. Calls to owners' own and Local models are not measured: their
//! credential carries no facts, and every method then does nothing.
use super::{now, typed_failure, ProviderFailure};
use crate::model_selection::FailureKind;
use anyhow::Result;
use serde_json::Value;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use webagent_usage::catalog_calls::{count, Facts, Outcome, Recorder, Row, Seen};

/// The credential's field that holds who pays for the call; never sent to a provider.
pub(crate) const FACTS: &str = "catalog_call";
/// What one picture in a request counts for: 1,500 tokens of four bytes.
const PICTURE_BYTES: u64 = 6_000;

/// One call's record in the making. Clones measure the same call; the last one dropped submits it.
#[derive(Clone, Default)]
pub struct CallMeter(Option<Arc<Call>>);

struct Call {
    facts: Facts,
    received: AtomicU64,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    sent: Option<Sent>,
    usage: Option<Value>,
    ended: Option<Ended>,
}

struct Sent {
    recorder: Recorder,
    call_id: String,
    request_bytes: u64,
    at: i64,
}

struct Ended {
    outcome: Outcome,
    /// Dropped or cancelled, so not ended by the provider.
    cut_off: bool,
    at: i64,
}

impl Call {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl CallMeter {
    /// The meter for a call with `tokens`; one that does nothing unless they are a catalog key.
    /// A catalog key that does not say who pays is refused.
    pub(crate) fn of(tokens: &Value) -> Result<Self> {
        let facts = &tokens[FACTS];
        if facts.is_null() {
            return Ok(Self::default());
        }
        let facts: Facts = serde_json::from_value(facts.clone()).unwrap_or_default();
        if facts.owner.is_empty() || facts.agent.is_empty() {
            return Err(typed_failure(
                FailureKind::PolicyRejected,
                false,
                "The Model catalog key does not say who pays for this call",
            ));
        }
        Ok(Self(Some(Arc::new(Call {
            facts,
            received: AtomicU64::new(0),
            state: Mutex::default(),
        }))))
    }

    /// Called right before the request goes out; without this there is no record. Keep the guard
    /// until the call returns. A catalog call that nobody would record is refused.
    pub(crate) fn sent(
        &self,
        recorder: Option<&Recorder>,
        request_bytes: impl FnOnce() -> u64,
    ) -> Result<Sending> {
        if let Some(call) = &self.0 {
            let recorder = recorder.cloned().ok_or_else(|| {
                typed_failure(
                    FailureKind::PolicyRejected,
                    false,
                    "Model catalog calls cannot be recorded here",
                )
            })?;
            call.state().sent = Some(Sent {
                recorder,
                call_id: format!("c_{}", uuid::Uuid::new_v4().simple()),
                request_bytes: request_bytes(),
                at: now() as i64,
            });
        }
        Ok(Sending(self.clone()))
    }

    /// Keep the counts of `answer` (an object with the provider's `usage`), if it reports any.
    pub(crate) fn usage(&self, answer: &Value) {
        if let Some(call) = &self.0 {
            if let Some(usage) = webagent_usage::reported(answer) {
                call.state().usage = Some(usage);
            }
        }
    }

    /// Count `bytes` of received text, tool arguments or thinking.
    pub(crate) fn received(&self, bytes: usize) {
        if let Some(call) = &self.0 {
            call.received.fetch_add(bytes as u64, Ordering::Relaxed);
        }
    }

    /// Say that a person stopped this call, or that a newer message replaced it. Only changes a
    /// call that was cut off: a full answer stays completed, a provider's error stays failed.
    pub fn stopped(&self) {
        if let Some(call) = &self.0 {
            if let Some(ended) = &mut call.state().ended {
                if ended.cut_off {
                    ended.outcome = Outcome::Stopped;
                }
            }
        }
    }

    /// Whether the call was cancelled or dropped before the provider ended it.
    pub fn cut_off(&self) -> bool {
        self.0.as_ref().is_some_and(|call| {
            let state = call.state();
            state.ended.as_ref().is_some_and(|ended| ended.cut_off)
        })
    }

    fn end(&self, outcome: Outcome, cut_off: bool) {
        if let Some(call) = &self.0 {
            call.state().ended.get_or_insert(Ended {
                outcome,
                cut_off,
                at: now() as i64,
            });
        }
    }
}

/// A request on its way. Dropped before [`Sending::ended`], it was cut off.
pub(crate) struct Sending(CallMeter);
impl Sending {
    /// The call returned `result`; only `Ok` is a completed call.
    pub(crate) fn ended<T>(self, result: &Result<T>) {
        match result {
            Ok(_) => self.0.end(Outcome::Completed, false),
            Err(error) => self.0.end(
                Outcome::Failed,
                error
                    .downcast_ref::<ProviderFailure>()
                    .is_some_and(|failure| failure.kind == FailureKind::Cancelled),
            ),
        }
    }
}
impl Drop for Sending {
    fn drop(&mut self) {
        // Keeps what `ended` said, if it was called.
        self.0.end(Outcome::Failed, true);
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        let received_bytes = self.received.load(Ordering::Relaxed);
        let state = std::mem::take(self.state.get_mut().unwrap_or_else(PoisonError::into_inner));
        let (Some(sent), Some(ended)) = (state.sent, state.ended) else {
            return;
        };
        let counts = count(
            ended.outcome,
            &Seen {
                usage: state.usage,
                request_bytes: sent.request_bytes,
                received_bytes,
            },
        );
        if counts.estimated && ended.outcome == Outcome::Completed {
            tracing::warn!(model = %self.facts.model, kind = %self.facts.kind,
                "The provider reported no usage for a Model catalog call; its tokens are estimated");
        }
        sent.recorder.submit(Row::new(
            &self.facts,
            sent.call_id,
            ended.outcome,
            counts,
            sent.at,
            ended.at,
        ));
    }
}

/// The bytes of text in a request: the length of every string, with a fixed size for each
/// embedded picture.
pub(crate) fn text_bytes(value: &Value) -> u64 {
    match value {
        Value::String(text) if text.starts_with("data:") && text.contains(";base64,") => {
            PICTURE_BYTES
        }
        Value::String(text) => text.len() as u64,
        Value::Array(values) => values.iter().map(text_bytes).sum(),
        Value::Object(fields) => {
            let kind = fields.get("type").and_then(Value::as_str);
            if matches!(kind, Some("base64" | "image_generation_call")) {
                return PICTURE_BYTES;
            }
            fields.values().map(text_bytes).sum()
        }
        _ => 0,
    }
}

#[cfg(test)]
#[path = "meter_tests.rs"]
mod tests;
