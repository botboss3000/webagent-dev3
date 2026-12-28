//! One connection to billing: the greeting, the work that belongs to it, and its orderly end.
use super::wire::{read_line, write, Wire, MOST_LINES, MOST_OPEN};
use super::{held, incoming, tiers, usage, Context};
use crate::access::billing::messages;
use crate::access::billing::wire::{self as lines, Answer, Body, Line, Refusal, VERSION};
use crate::access::billing_store as stored;
use crate::store::StoreRootExt;
use anyhow::{anyhow, bail, Result};
use serde_json::json;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::BufReader;
use tokio::net::UnixStream;
use tokio::sync::{mpsc, OwnedSemaphorePermit, Semaphore};
use tokio_util::sync::CancellationToken;

/// How a connection ended, or why there was none.
pub(super) enum End {
    /// Billing speaks another version of the protocol.
    OtherVersion,
    /// Anything else, in words without content.
    Closed(String),
}

/// One request of billing's on its way to the worker, holding one of the places.
struct Incoming {
    id: String,
    kind: String,
    body: Body,
    _place: OwnedSemaphorePermit,
}

/// Connects, greets and works until either side or `stop` ends it. When this returns, nothing
/// of the connection runs any more.
pub(super) async fn run(
    context: &Context,
    path: &str,
    uid: u32,
    timeout: Duration,
    stop: &CancellationToken,
    prepared: &mut bool,
) -> End {
    match open(context, path, uid, timeout, stop, prepared).await {
        Ok(end) => end,
        Err(error) => End::Closed(format!("{error:#}")),
    }
}

/// Brings the account list up to date before billing first sees it: rows made before the list
/// existed are missing from it, and an account that billing does not see is Free to it.
async fn prepare(context: &Context) -> Result<()> {
    let accounts = async {
        context
            .app
            .store
            .access_repository()
            .reconcile_account_tiers()
            .await?;
        let now = u64::try_from(context.now()).unwrap_or(0);
        crate::phase3_api::end_due_tiers(&context.app, now).await?;
        anyhow::Ok(())
    };
    if let Err(error) = accounts.await {
        context
            .alert(
                "billing_accounts",
                &context.day(),
                "critical",
                "The app could not read every account, so it does not connect to billing.",
            )
            .await;
        return Err(error.context("Accounts not ready for billing"));
    }
    Ok(())
}

async fn open(
    context: &Context,
    path: &str,
    uid: u32,
    timeout: Duration,
    stop: &CancellationToken,
    prepared: &mut bool,
) -> Result<End> {
    let connected = tokio::select! {
        () = stop.cancelled() => bail!("stopped"),
        connected = tokio::time::timeout(timeout, UnixStream::connect(path)) => connected,
    };
    let stream = connected.map_err(|_| anyhow!("connecting took too long"))??;
    let peer = stream.peer_cred()?.uid();
    if peer != uid {
        bail!("the socket belongs to account {peer}");
    }
    if !*prepared {
        prepare(context).await?;
        *prepared = true;
    }
    let (read, socket) = stream.into_split();
    let mut reader = BufReader::new(read);
    let (sender, outgoing) = mpsc::channel(MOST_LINES);
    // Ends what belongs to this connection; `stop` ends it from outside.
    let closed = stop.child_token();
    let wire = Arc::new(Wire::new(
        sender,
        timeout,
        context.hub.pace().start,
        closed.clone(),
    ));
    let written = CancellationToken::new();
    let writer = tokio::spawn(write(socket, outgoing, closed.clone(), written.clone()));
    let end = async {
        if let Some(end) = greet(context, &wire, &mut reader, timeout, &closed).await? {
            return Ok(end);
        }
        *held(&context.hub.wire) = Some(wire.clone());
        let reason = work(context, &wire, &mut reader).await;
        Ok(End::Closed(reason))
    }
    .await;
    // The last answers still leave, if billing takes them.
    written.cancel();
    let abort = writer.abort_handle();
    if tokio::time::timeout(timeout, writer).await.is_err() {
        abort.abort();
    }
    end
}

/// Sends `hello` and stores the answer. `Some`: billing speaks another version.
async fn greet(
    context: &Context,
    wire: &Wire,
    reader: &mut BufReader<tokio::net::unix::OwnedReadHalf>,
    timeout: Duration,
    closed: &CancellationToken,
) -> Result<Option<End>> {
    let standing = stored::standing(context.pool()).await?;
    let (feed_id, newest_seq) = webagent_usage::catalog_calls::feed(context.pool()).await?;
    let newest_change = webagent_accounts::newest_tier_change(context.accounts()).await?;
    let confirmed = standing.billing_id.as_ref().map(|billing_id| {
        json!({"billing_id":billing_id,"seq":standing.link.read_seq,"call_id":standing.read_call_id,
            "prices_revision":standing.prices_revision,"charging_since":standing.charging_since})
    });
    let id = "hello";
    let line = lines::request(
        id,
        "hello",
        json!({"protocol":VERSION,"app_version":context.version,"feed_id":feed_id,
            "newest_seq":newest_seq,"newest_change":newest_change,"confirmed":confirmed}),
    );
    wire.send(line.ok_or_else(|| anyhow!("greeting too long"))?);
    let line = tokio::select! {
        () = closed.cancelled() => bail!("ended during the greeting"),
        line = tokio::time::timeout(timeout, read_line(reader)) => line,
    };
    let line = line
        .map_err(|_| anyhow!("no answer to the greeting"))??
        .ok_or_else(|| anyhow!("closed during the greeting"))?
        .map_err(|close| anyhow!(close.name()))?;
    let (version, line) = lines::parse_greeting(&line).map_err(|close| anyhow!(close.name()))?;
    let answer = match line {
        Line::Answer { re, answer } if re == id => answer,
        _ => bail!("no answer to the greeting"),
    };
    if version != VERSION
        || answer.error() == "protocol_mismatch"
        || (answer.ok && answer.body.get("protocol") != Some(&json!(VERSION)))
    {
        return Ok(Some(End::OtherVersion));
    }
    accept(context, &answer).await?;
    Ok(None)
}

/// Stores what the greeting's answer says, before anything uses it.
async fn accept(context: &Context, answer: &Answer) -> Result<()> {
    if !answer.ok {
        bail!("greeting refused: {}", code(answer.error()));
    }
    let billing_id = answer
        .body
        .get("billing_id")
        .and_then(serde_json::Value::as_str)
        .filter(|id| lines::valid_id(id))
        .ok_or_else(|| anyhow!("the greeting names no billing_id"))?;
    let heard = messages::heard("hello", answer)
        .map_err(|_| anyhow!("the answer to the greeting is incomplete"))?;
    stored::greeted(
        context.pool(),
        context.accounts(),
        billing_id,
        &heard,
        context.now(),
    )
    .await
}

/// An error code as it may be logged: billing's own words never are.
pub(super) fn code(code: &str) -> &str {
    if lines::valid_id(code) {
        code
    } else {
        "unreadable code"
    }
}

/// Everything after the greeting, until the connection ends. Returns why it did.
async fn work(
    context: &Context,
    wire: &Arc<Wire>,
    reader: &mut BufReader<tokio::net::unix::OwnedReadHalf>,
) -> String {
    let (queue, waiting) = mpsc::unbounded_channel();
    let worker = tokio::spawn(answer_requests(context.clone(), wire.clone(), waiting));
    let tiers = tokio::spawn(tiers::send(context.clone(), wire.clone()));
    let usage = tokio::spawn(usage::announce(context.clone(), wire.clone()));
    let reason = tokio::select! {
        reason = read(context, wire, reader, &queue) => reason,
        () = wire.closed.cancelled() => "ended by the app".to_owned(),
    };
    // Nobody finds this connection any more, and whoever waits for an answer stops waiting.
    *held(&context.hub.wire) = None;
    wire.closed.cancel();
    wire.end();
    // The message being handled is finished, or it could still write after the next greeting.
    for (name, task) in [("messages", worker), ("tiers", tiers), ("usage", usage)] {
        if task.await.is_err() {
            tracing::error!(name, "A part of the billing connection failed");
        }
    }
    reason
}

/// Settles answers and queues requests until the connection ends. It never waits for a handler,
/// so a slow one delays no answer.
async fn read(
    context: &Context,
    wire: &Wire,
    reader: &mut BufReader<tokio::net::unix::OwnedReadHalf>,
    queue: &mpsc::UnboundedSender<Incoming>,
) -> String {
    let places = Arc::new(Semaphore::new(MOST_OPEN));
    loop {
        let line = match read_line(reader).await {
            Ok(Some(Ok(line))) => line,
            Ok(Some(Err(close))) => return close.name().to_owned(),
            Ok(None) => return "closed by billing".to_owned(),
            Err(error) => return format!("reading failed: {:?}", error.kind()),
        };
        match lines::parse(&line) {
            Err(close) => return close.name().to_owned(),
            Ok(Line::Answer { re, answer }) => {
                let Some(settled) = wire.settle(&re, answer) else {
                    continue;
                };
                if settled.heard != messages::Heard::default() {
                    let now = context.now();
                    if let Err(error) = stored::remember(context.pool(), &settled.heard, now).await
                    {
                        // Not handed over, so nobody acts on what the app does not know.
                        return format!("billing's state not stored: {error:#}");
                    }
                }
                settled.deliver();
            }
            Ok(Line::Request { id, kind, body }) => match places.clone().try_acquire_owned() {
                Ok(place) => {
                    // The worker ends only after this loop.
                    let _ = queue.send(Incoming {
                        id,
                        kind,
                        body,
                        _place: place,
                    });
                }
                Err(_) => wire.send(lines::answer(&id, Err(Refusal::unavailable()))),
            },
        }
    }
}

/// Handles billing's requests one at a time in the order they came. When the connection ends,
/// the one being handled is finished and the others are dropped: billing sends them again.
async fn answer_requests(
    context: Context,
    wire: Arc<Wire>,
    mut waiting: mpsc::UnboundedReceiver<Incoming>,
) {
    loop {
        let message = tokio::select! {
            biased;
            () = wire.closed.cancelled() => return,
            message = waiting.recv() => message,
        };
        let Some(Incoming {
            id,
            kind,
            body,
            _place,
        }) = message
        else {
            return;
        };
        let answer = incoming::handle(&context, &kind, &body).await;
        if let Err(refusal) = &answer {
            tracing::warn!(
                kind = code(&kind),
                error = refusal.code,
                "Billing's message refused"
            );
        }
        wire.send(lines::answer(&id, answer));
    }
}
