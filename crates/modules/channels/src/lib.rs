//! Messaging apps of an agent (docs/channels.md): people write to the agent's own bot, the
//! agent answers there, and the conversation is an ordinary chat of that agent in the app.
//!
//! This crate holds the rules only: the switch file, the webhook's proof, what an update from
//! the messaging app says, how an answer is split, the commands, the fixed texts and the calls
//! to the messaging app behind [`Transport`]. Tables are in `host-storage`, routes and the
//! worker in `host`.
pub mod commands;
pub mod proof;
pub mod settings;
pub mod split;
pub mod telegram;
pub mod texts;
pub mod update;

#[cfg(any(test, feature = "pretend"))]
pub mod pretend;

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
pub use webagent_web_egress::{Failure, HeaderMap};

/// Bytes of one answer from the messaging app read at most.
pub const MAX_ANSWER: usize = 64 * 1024;
/// Time for one call to the messaging app, look-up and connection included.
pub const LIMIT: Duration = Duration::from_secs(10);

/// The messaging apps this module knows.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum App {
    Telegram,
}

impl App {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Telegram => "telegram",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        (value == "telegram").then_some(Self::Telegram)
    }

    /// The longest text of one message, in characters.
    #[must_use]
    pub fn longest(self) -> usize {
        match self {
            Self::Telegram => 4_096,
        }
    }
}

/// One call to the messaging app.
#[derive(Clone, Debug)]
pub struct Request {
    pub url: url::Url,
    pub body: Vec<u8>,
}

/// What the messaging app answered, whatever the status.
#[derive(Clone, Debug)]
pub struct Answer {
    pub status: u16,
    /// The start of the body, at most [`MAX_ANSWER`] bytes.
    pub body: Vec<u8>,
}

/// A boxed `Send` future.
pub type Pending<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// How calls reach the messaging app: the guarded web client in the app, a pretend one in tests.
pub trait Transport: Sync {
    fn send(&self, request: Request) -> Pending<'_, Result<Answer, Failure>>;
}

/// The guarded web client: public https addresses only, no redirect, bounded size and time.
pub struct Web;

impl Transport for Web {
    fn send(&self, request: Request) -> Pending<'_, Result<Answer, Failure>> {
        Box::pin(async move {
            let mut headers = HeaderMap::new();
            let json = "application/json"
                .parse()
                .map_err(|_| Failure::Connection)?;
            headers.insert("content-type", json);
            let answer =
                webagent_web_egress::post(&request.url, headers, request.body, LIMIT, MAX_ANSWER)
                    .await?;
            Ok(Answer {
                status: answer.status,
                body: answer.body,
            })
        })
    }
}

/// How a send ended. Only [`Sent::NotTaken`] may be tried again: after [`Sent::Unknown`] the
/// message may have arrived, and sending it again could double it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Sent {
    /// Taken; the messaging app's own id of the message.
    Taken(String),
    /// Clearly not taken; try again after this many seconds.
    NotTaken(u64),
    /// Refused for good (blocked by the person, chat gone, key withdrawn); the reason word.
    Refused(&'static str),
    /// Nobody can tell whether it arrived.
    Unknown,
}

/// Whether a failure happened before anything of the request left this server, so that the
/// messaging app cannot have taken it: the address was refused, or no secure connection came
/// about. A plain connection failure may also be a connection cut after the request was sent,
/// so it counts as unknown.
#[must_use]
pub fn never_left(failure: &Failure) -> bool {
    matches!(failure, Failure::Address | Failure::Tls)
}
