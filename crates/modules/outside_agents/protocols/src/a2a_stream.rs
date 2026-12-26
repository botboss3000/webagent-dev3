//! Following an ask while its caller waits: the event stream and the answer that is held back
//! (docs/outside-agents/protocols.md, sections 7.3 and 7.5). Both end when the caller hangs up
//! and never touch the work itself.
use crate::a2a_task::{artifact, room, status, task, Shown};
use crate::a2a_wire::{result, Fault};
use crate::asks::{read, Ask};
use crate::caller::{Caller, Refusal};
use crate::store::State;
use crate::ChatPort;
use anyhow::Result;
use axum::body::Body;
use axum::http::header::CONTENT_TYPE;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_util::stream::unfold;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::convert::Infallible;
use std::time::Duration;
use tokio::time::{sleep, Instant};
use webagent_app_access::request_limits::StreamSlot;

const PROBE: Duration = Duration::from_secs(1);
/// How often the caller's rights are read again.
const RECHECK: Duration = Duration::from_secs(3);
/// The proxy in front cuts a connection that stays silent much longer.
const SIGN_OF_LIFE: Duration = Duration::from_secs(15);
/// How often the words for the person are read again while the same request waits: each reading
/// locks the app's database for a moment, and only a used or old link changes them.
const WORDS: Duration = Duration::from_secs(15);
const LONGEST: Duration = Duration::from_secs(3600);
/// Seconds to wait when too many answers are open already.
const SLOT_WAIT: u64 = 5;

/// A place for one more open answer.
pub(crate) fn slot(caller: &Caller) -> Result<StreamSlot, Refusal> {
    caller.slot().ok_or(Refusal::TooMany(SLOT_WAIT))
}

/// An ask looked at again and again for one caller.
pub(crate) struct Watch<P: 'static> {
    caller: Caller,
    chats: &'static P,
    id: Value,
    shown: Shown,
    ends: Instant,
    checked: Instant,
    _slot: StreamSlot,
}

impl<P: ChatPort + 'static> Watch<P> {
    /// Watch for request `id`, whose caller was let in just now.
    pub fn new(
        caller: Caller,
        chats: &'static P,
        id: Value,
        shown: Shown,
        slot: StreamSlot,
    ) -> Self {
        let now = Instant::now();
        Self {
            caller,
            chats,
            id,
            shown,
            ends: now + LONGEST,
            checked: now,
            _slot: slot,
        }
    }

    /// `None` once the caller may be told nothing more.
    async fn still_open(&mut self) -> Option<()> {
        self.caller.still_open().await.ok()?;
        self.checked = Instant::now();
        Some(())
    }

    /// The ask a moment later; `None` when the answer ends here.
    async fn look(&mut self, ask: &str) -> Option<Ask> {
        tokio::select! {
            () = self.caller.app.stop.cancelled() => return None,
            () = sleep(PROBE) => {}
        }
        if self.checked.elapsed() >= RECHECK {
            self.still_open().await?;
        }
        let app = &self.caller.app;
        match read(app, self.chats, &self.caller.connection, ask).await {
            Ok(found) => found,
            Err(error) => {
                tracing::warn!(status = %error.0, "An outside agent's answer broke off");
                None
            }
        }
    }

    async fn task(&self, ask: &Ask) -> Result<Value> {
        let task = task(&self.caller, ask, self.shown, &mut room()).await?;
        Ok(json!({"task":task}))
    }

    /// The JSON answer once `ask` ended or needs the person. Until then the body is a space now
    /// and then, which JSON allows in front.
    pub fn answer(self, ask: Ask) -> Response {
        let start = Some((self, ask, Instant::now()));
        let body = unfold(start, |state| async move {
            let (mut watch, mut ask, spoken) = state?;
            loop {
                if settled(&ask) || Instant::now() >= watch.ends {
                    watch.still_open().await?;
                    let answer = match watch.task(&ask).await {
                        Ok(task) => result(&watch.id, &task),
                        Err(error) => Fault::from(error).body(&watch.id),
                    };
                    return Some((Ok::<_, Infallible>(answer.to_string()), None));
                }
                if spoken.elapsed() >= SIGN_OF_LIFE {
                    return Some((Ok(" ".into()), Some((watch, ask, Instant::now()))));
                }
                ask = watch.look(&ask.id).await?;
            }
        });
        (
            [(CONTENT_TYPE, "application/json")],
            Body::from_stream(body),
        )
            .into_response()
    }

    /// The event stream of `ask`: the task, every change, the answer and the end.
    pub async fn events(self, ask: Ask) -> Result<Response, Fault> {
        let first = self.task(&ask).await?;
        let start = Events {
            seen: first["task"]["status"].clone(),
            waiting: VecDeque::from([first]),
            request: request(&ask),
            read: Instant::now(),
            over: ask.state.ended(),
            ask: ask.id,
            watch: self,
        };
        let events = unfold(start, |mut events| async move {
            loop {
                if let Some(next) = events.waiting.pop_front() {
                    let data = result(&events.watch.id, &next).to_string();
                    let event = Event::default().data(data);
                    return Some((Ok::<_, Infallible>(event), events));
                }
                if events.over || Instant::now() >= events.watch.ends {
                    return None;
                }
                events.follow().await?;
            }
        });
        Ok(Sse::new(events)
            .keep_alive(KeepAlive::new().interval(SIGN_OF_LIFE))
            .into_response())
    }
}

/// Whether a caller that waits is answered now.
pub(crate) fn settled(ask: &Ask) -> bool {
    ask.state.ended() || ask.state == State::Waiting
}

/// The request to the person that `ask` waits for.
fn request(ask: &Ask) -> Option<String> {
    ask.waiting.as_ref().map(|waiting| waiting.id.clone())
}

struct Events<P: 'static> {
    watch: Watch<P>,
    ask: String,
    /// What is still to be sent.
    waiting: VecDeque<Value>,
    /// The status sent last.
    seen: Value,
    /// The request to the person it was about, and when it was read.
    request: Option<String>,
    read: Instant,
    over: bool,
}

impl<P: ChatPort + 'static> Events<P> {
    /// Look once more and line up what changed.
    async fn follow(&mut self) -> Option<()> {
        let ask = self.watch.look(&self.ask).await?;
        let request = request(&ask);
        if request.is_some() && request == self.request && self.read.elapsed() < WORDS {
            return Some(());
        }
        let status = match status(&self.watch.caller, &ask).await {
            Ok(status) => status,
            Err(error) => {
                tracing::warn!(%error, "An outside agent's stream broke off");
                return None;
            }
        };
        self.request = request;
        self.read = Instant::now();
        if status == self.seen {
            return Some(());
        }
        self.watch.still_open().await?;
        match artifact(&self.watch.caller.app, &ask, &mut room()).await {
            Ok(None) => {}
            Ok(Some(artifact)) => self.waiting.push_back(json!({"artifactUpdate":{
                "taskId":ask.id,"contextId":ask.chat,"artifact":artifact,
                "append":false,"lastChunk":true}})),
            Err(error) => {
                tracing::warn!(%error, "An outside agent's stream broke off");
                return None;
            }
        }
        self.waiting.push_back(json!({"statusUpdate":{
            "taskId":ask.id,"contextId":ask.chat,"status":status}}));
        self.over = ask.state.ended();
        self.seen = status;
        Some(())
    }
}
