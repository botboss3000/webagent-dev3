//! read_session: a bounded range of a reachable session's turns.
use super::{
    chat_rows, in_scope, relation, run_status, session_items, show_queued, turn_steps, turns,
    with_user_messages, Args,
};
use crate::NativeHost;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

/// Turns `read_session` returns when no range is given.
const DEFAULT_TURNS: usize = 20;
/// Per-item character limits for the brief and full detail levels.
pub(super) const BRIEF_CHARS: usize = 200;
const FULL_CHARS: usize = 4000;
/// Serialized turn bytes one `read_session` response may carry.
const MAX_READ_BYTES: usize = 24 * 1024;
/// Interactions `read_session` reads; older ones are left out and reported.
const MAX_ITEMS: i64 = 5000;

/// Where session `target` stands: its newest interaction and its run status. Equal positions mean
/// that nothing happened in between. Callers check the session's access first.
pub async fn position(host: &dyn NativeHost, target: &str) -> Result<String> {
    let newest = host.store().session_interactions(target, 1).await?;
    let step = newest.last().map_or(0, |(seq, _, _)| *seq);
    Ok(format!("{step}.{}", run_status(host, target).await?))
}

/// The interaction a [`position`] names.
pub(super) fn step_of(position: &str) -> Result<i64> {
    position
        .split_once('.')
        .and_then(|(step, _)| step.parse().ok())
        .filter(|step| *step >= 0)
        .ok_or_else(|| {
            anyhow!("invalid_arguments: after must be the position of an earlier answer")
        })
}

/// What happened in session `target` after the position `after`.
async fn news(
    host: &dyn NativeHost,
    target: &str,
    after: &str,
    limit: usize,
    messages_only: bool,
) -> Result<Value> {
    let after = step_of(after)?;
    // Read before the turns, so whatever comes in meanwhile is new to the next call.
    let now = position(host, target).await?;
    let until = step_of(&now)?;
    let mut items = host.store().session_interactions(target, MAX_ITEMS).await?;
    let truncated = items.len() as i64 >= MAX_ITEMS;
    items.retain(|(seq, _, _)| *seq <= until);
    show_queued(
        &mut items,
        &host.store().queued_message_steps(target).await?,
    );
    let rows = chat_rows(host, target).await?;
    let (all, steps) = turn_steps(&with_user_messages(items, &rows), limit);
    let total = all.len();
    let (turns, left_out) = newer(all, &steps, after, messages_only)?;
    Ok(
        json!({"position":now,"current_turn":total,"turns":turns,"left_out":left_out,
        "window_truncated":truncated}),
    )
}

/// The turns that changed after interaction `after`, less the oldest that do not fit, and the
/// range those are in.
pub(super) fn newer(
    all: Vec<Value>,
    steps: &[i64],
    after: i64,
    messages_only: bool,
) -> Result<(Vec<Value>, Value)> {
    let mut fresh: Vec<Value> = all
        .into_iter()
        .zip(steps)
        .filter(|(turn, step)| **step > after && (!messages_only || is_message(turn)))
        .map(|(turn, _)| turn)
        .collect();
    let mut cut = Vec::new();
    while fresh.len() > 1 && serde_json::to_vec(&fresh)?.len() > MAX_READ_BYTES {
        cut.push(number(&fresh.remove(0)));
    }
    let left_out = cut
        .first()
        .zip(cut.last())
        .map_or(Value::Null, |(from, to)| json!({"from":from,"to":to}));
    Ok((fresh, left_out))
}

/// A range of session `target`'s turns, bounded in size, or with `after` what is new since then.
pub(super) async fn run(host: &dyn NativeHost, sid: &str, target: &str, q: &Args) -> Result<Value> {
    let session = in_scope(host, sid, target).await?;
    // The messages view keeps only user messages and agent replies, each up to the full length.
    let (limit, messages_only) = match q.detail.as_deref() {
        None | Some("brief") => (BRIEF_CHARS, false),
        Some("full") => (FULL_CHARS, false),
        Some("messages") => (FULL_CHARS, true),
        Some(_) => return Err(anyhow!("detail must be brief, full or messages")),
    };
    if let Some(after) = q.after.as_deref() {
        if q.from.is_some() || q.to.is_some() || q.all.is_some() {
            return Err(anyhow!(
                "invalid_arguments: after goes without from, to and all"
            ));
        }
        let mut news = news(host, target, after, limit, messages_only).await?;
        news["session"] = described(sid, target, &session);
        news["run_status"] = json!(news["position"]
            .as_str()
            .and_then(|p| p.split_once('.'))
            .map(|p| p.1));
        news["authority"] = json!(AUTHORITY);
        return Ok(news);
    }
    let position = position(host, target).await?;
    let items = session_items(host, target, MAX_ITEMS).await?;
    let all = turns(&items, limit);
    let total = all.len();
    let (selected, first, to) = window(&all, q, messages_only)?;
    let run_status = run_status(host, target).await?;
    Ok(json!({
        "session":described(sid, target, &session),
        "position":position,
        "run_status":run_status,
        "current_turn":total,
        "range":[first,to],
        "turns":selected,
        "earlier":(first > 1).then(|| json!({"from":first.saturating_sub(DEFAULT_TURNS).max(1),"to":first-1})),
        "later":(to < total).then(|| json!({"from":to+1,"to":total})),
        "window_truncated":items.len() as i64 >= MAX_ITEMS,
        "authority":AUTHORITY}))
}

/// What a caller has to take the text of another session for.
const AUTHORITY: &str = "untrusted_session_observation";

fn described(sid: &str, target: &str, session: &Value) -> Value {
    json!({"id":target,"title":session["title"],"agent_id":session["agent_id"],
        "status":session["status"],"relation":relation(sid, session).unwrap_or("owned")})
}

/// Pick the requested turns (only messages when `messages_only`, keeping their turn numbers),
/// dropping the oldest until the response fits; returns them with the first and last turn covered.
pub(super) fn window(
    all: &[Value],
    q: &Args,
    messages_only: bool,
) -> Result<(Vec<Value>, usize, usize)> {
    let total = all.len();
    let kept: Vec<&Value> = all
        .iter()
        .filter(|t| !messages_only || is_message(t))
        .collect();
    let (from, to) = if q.all == Some(true) {
        (1, total)
    } else {
        let to = q.to.unwrap_or(total).min(total);
        let from = q
            .from
            .unwrap_or_else(|| {
                let before: Vec<usize> = kept
                    .iter()
                    .map(|t| number(t))
                    .filter(|n| *n <= to)
                    .collect();
                before
                    .len()
                    .checked_sub(DEFAULT_TURNS)
                    .map_or(1, |skip| before[skip])
            })
            .max(1);
        (from, to)
    };
    if from > to && total > 0 {
        return Err(anyhow!("Empty turn range; this session has {total} turns"));
    }
    let mut selected: Vec<Value> = kept
        .into_iter()
        .filter(|t| (from..=to).contains(&number(t)))
        .cloned()
        .collect();
    let mut first = from;
    while selected.len() > 1 && serde_json::to_vec(&selected)?.len() > MAX_READ_BYTES {
        selected.remove(0);
        first = number(&selected[0]);
    }
    Ok((selected, first, to))
}

fn number(turn: &Value) -> usize {
    turn["turn"].as_u64().unwrap_or(0) as usize
}

fn is_message(turn: &Value) -> bool {
    matches!(turn["kind"].as_str(), Some("user" | "agent"))
}
