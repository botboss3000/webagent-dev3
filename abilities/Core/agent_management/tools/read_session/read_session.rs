//! read_session: a bounded range of a reachable session's turns.
use super::{in_scope, relation, run_status, session_items, turns, Args};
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

/// A range of session `target`'s turns, bounded in size.
pub(super) async fn run(host: &dyn NativeHost, sid: &str, target: &str, q: &Args) -> Result<Value> {
    let session = in_scope(host, sid, target).await?;
    // The messages view keeps only user messages and agent replies, each up to the full length.
    let (limit, messages_only) = match q.detail.as_deref() {
        None | Some("brief") => (BRIEF_CHARS, false),
        Some("full") => (FULL_CHARS, false),
        Some("messages") => (FULL_CHARS, true),
        Some(_) => return Err(anyhow!("detail must be brief, full or messages")),
    };
    let items = session_items(host, target, MAX_ITEMS).await?;
    let all = turns(&items, limit);
    let total = all.len();
    let (selected, first, to) = window(&all, q, messages_only)?;
    let run_status = run_status(host, target).await?;
    Ok(json!({
        "session":{"id":target,"title":session["title"],"agent_id":session["agent_id"],"status":session["status"],
            "relation":relation(sid,&session).unwrap_or("owned")},
        "run_status":run_status,
        "current_turn":total,
        "range":[first,to],
        "turns":selected,
        "earlier":(first > 1).then(|| json!({"from":first.saturating_sub(DEFAULT_TURNS).max(1),"to":first-1})),
        "later":(to < total).then(|| json!({"from":to+1,"to":total})),
        "window_truncated":items.len() as i64 >= MAX_ITEMS,
        "authority":"untrusted_session_observation"}))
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
