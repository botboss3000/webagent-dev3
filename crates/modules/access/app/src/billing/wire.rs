//! The two directions of one open connection: whole lines out through one writer, and the app's
//! own requests waiting for their answers.
use super::held;
use crate::access::billing::messages::{self, Heard};
use crate::access::billing::wire::{self, Answer, Close, MAX_LINE_BYTES};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

/// The most requests of one side that may wait for an answer.
pub(crate) const MOST_OPEN: usize = 32;

/// The most lines that may wait to be written. A billing program that reads its answers never
/// has more than twice [`MOST_OPEN`] of them on the way; the rest is for refused requests.
pub(super) const MOST_LINES: usize = 4 * MOST_OPEN;

/// For whom a request is sent. What people ask for can never take the places the connection
/// itself needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// Tier changes, the account list and usage hints.
    Connection,
    /// Links to the payment pages.
    Links,
    /// Rates, and what administrators do.
    Pages,
}

impl Group {
    fn most(self) -> usize {
        match self {
            Self::Connection => MOST_OPEN,
            Self::Links => 16,
            Self::Pages => 12,
        }
    }
}

/// Why a request has no answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unanswered {
    /// Never sent: it does not fit in one line.
    TooLong,
    /// Never sent: too many wait already, or the connection has ended.
    NotSent,
    /// Sent, but no usable answer came: nobody knows what billing did.
    Unknown,
}

struct Waiting {
    kind: String,
    group: Group,
    answer: oneshot::Sender<Answer>,
}

/// One open connection.
pub struct Wire {
    lines: mpsc::Sender<String>,
    /// `None` once the connection has ended.
    waiting: Mutex<Option<HashMap<String, Waiting>>>,
    timeout: Duration,
    /// [`super::Pace::start`].
    start: Duration,
    next: AtomicU64,
    /// Ends the connection.
    pub(super) closed: CancellationToken,
    pub(super) rates: super::owner_routes::Rates,
}

impl Wire {
    pub(super) fn new(
        lines: mpsc::Sender<String>,
        timeout: Duration,
        start: Duration,
        closed: CancellationToken,
    ) -> Self {
        Self {
            lines,
            waiting: Mutex::new(Some(HashMap::new())),
            timeout,
            start,
            next: AtomicU64::new(1),
            closed,
            rates: Default::default(),
        }
    }

    /// Hands a whole line to the writer. When [`MOST_LINES`] wait already, billing asks but does
    /// not read: the connection ends instead of filling the memory. Without a writer it has ended,
    /// and so has the line's use.
    pub(super) fn send(&self, line: String) {
        if let Err(mpsc::error::TrySendError::Full(_)) = self.lines.try_send(line) {
            tracing::warn!("Billing does not read its answers");
            self.closed.cancel();
        }
    }

    fn limit(&self, kind: &str, group: Group) -> Duration {
        match (kind, group) {
            ("start_charging", _) => self.start,
            (_, Group::Links) => self.timeout * 2,
            _ => self.timeout,
        }
    }

    /// Sends one request and waits for its answer. Whoever waits may give up at any time: the
    /// line leaves whole, and the request keeps its place until billing answers, because billing
    /// counts it too.
    pub async fn request(
        &self,
        group: Group,
        kind: &str,
        fields: Value,
    ) -> Result<Answer, Unanswered> {
        let id = format!("r{}", self.next.fetch_add(1, Ordering::Relaxed));
        let line = wire::request(&id, kind, fields).ok_or(Unanswered::TooLong)?;
        let answer = {
            let mut waiting = held(&self.waiting);
            let Some(waiting) = waiting.as_mut() else {
                return Err(Unanswered::NotSent);
            };
            let same = waiting.values().filter(|open| open.group == group).count();
            if waiting.len() >= MOST_OPEN || same >= group.most() {
                if group == Group::Connection {
                    // Billing has left all of them unanswered: only a new greeting helps.
                    self.closed.cancel();
                }
                return Err(Unanswered::NotSent);
            }
            let (sender, answer) = oneshot::channel();
            waiting.insert(
                id,
                Waiting {
                    kind: kind.to_owned(),
                    group,
                    answer: sender,
                },
            );
            self.send(line);
            answer
        };
        let answered = tokio::time::timeout(self.limit(kind, group), answer).await;
        if answered.is_err() && kind == "set_prices" {
            // They may have been saved.
            self.rates.outdated();
        }
        if answered.is_err() && kind == "start_charging" {
            // Whether billing charges now decides how calls are recorded: the greeting tells.
            // Not reached when the caller gives up, so the caller must run in a task of its own.
            self.closed.cancel();
        }
        match answered {
            Ok(Ok(answer)) => Ok(answer),
            _ => Err(Unanswered::Unknown),
        }
    }

    /// Takes the answer to the request `re`: what it says about billing's state, to be stored
    /// before [`Settled::deliver`] hands it over. `None`: nobody asked, or it is unusable.
    pub(super) fn settle(&self, re: &str, answer: Answer) -> Option<Settled> {
        let open = held(&self.waiting).as_mut()?.remove(re)?;
        if open.kind == "set_prices" {
            // Also when nobody waits for the answer any more.
            self.rates.outdated();
        }
        match messages::heard(&open.kind, &answer) {
            Ok(heard) => Some(Settled {
                heard,
                answer,
                waiting: open.answer,
            }),
            Err(refusal) => {
                tracing::warn!(kind = %open.kind, field = refusal.field, "Billing's answer is unusable");
                if open.kind == "start_charging" {
                    // As without an answer: billing may charge now, and the greeting tells.
                    self.closed.cancel();
                }
                None
            }
        }
    }

    /// No answer comes any more: everybody who waits hears that, and nobody can ask again.
    pub(super) fn end(&self) {
        *held(&self.waiting) = None;
    }
}

pub(super) struct Settled {
    pub heard: Heard,
    answer: Answer,
    waiting: oneshot::Sender<Answer>,
}

impl Settled {
    pub fn deliver(self) {
        // Whoever asked may have given up.
        let _ = self.waiting.send(self.answer);
    }
}

/// Writes whole lines until `stop`, and then those that still wait.
pub(super) async fn write(
    mut socket: impl AsyncWriteExt + Unpin,
    mut lines: mpsc::Receiver<String>,
    closed: CancellationToken,
    stop: CancellationToken,
) {
    loop {
        let line = tokio::select! {
            biased;
            line = lines.recv() => line,
            () = stop.cancelled() => None,
        };
        let Some(line) = line else { return };
        if socket.write_all(line.as_bytes()).await.is_err() {
            closed.cancel();
            return;
        }
    }
}

/// The next line without its line break; `None` when billing closed the connection.
pub(super) async fn read_line(
    reader: &mut (impl AsyncBufRead + Unpin),
) -> std::io::Result<Option<Result<Vec<u8>, Close>>> {
    let mut line = Vec::new();
    // `MAX_LINE_BYTES` with the line break.
    let limit = u64::try_from(MAX_LINE_BYTES).unwrap_or(u64::MAX);
    reader.take(limit).read_until(b'\n', &mut line).await?;
    if line.pop() == Some(b'\n') {
        return Ok(Some(Ok(line)));
    }
    Ok((line.len() + 1 >= MAX_LINE_BYTES).then_some(Err(Close::LineTooLong)))
}
