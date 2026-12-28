//! Tells billing about newly recorded calls; billing then reads them (`incoming`).
use super::wire::{Group, Wire};
use super::{until, Context};
use crate::access::billing_link::State;
use crate::access::billing_store as stored;
use anyhow::Result;
use serde_json::json;
use std::sync::Arc;
use tokio::time::Instant;
use webagent_usage::catalog_calls;

/// Runs until the connection ends. The look is two indexed reads.
pub(super) async fn announce(context: Context, wire: Arc<Wire>) {
    let pace = context.hub.pace();
    // The newest call billing was told about, and when. The greeting named the first.
    let mut told: Option<(i64, Instant)> = None;
    while !wire.closed.is_cancelled() {
        match due(&context, &mut told).await {
            Ok(Some(newest)) => {
                // Without authority: billing's answer changes nothing here.
                let _ = wire
                    .request(
                        Group::Connection,
                        "usage_ready",
                        json!({"newest_seq":newest}),
                    )
                    .await;
            }
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "Recorded calls for billing not looked at"),
        }
        until(Instant::now() + pace.look, &wire.closed).await;
    }
}

/// The newest call when billing should hear of it: there is a new one, or one has stayed unread.
/// The second keeps a paused app going, which records nothing new.
async fn due(context: &Context, told: &mut Option<(i64, Instant)>) -> Result<Option<i64>> {
    let (_, newest) = catalog_calls::feed(context.pool()).await?;
    let (last, at) = *told.get_or_insert((newest, Instant::now()));
    if newest > last {
        *told = Some((newest, Instant::now()));
        return Ok(Some(newest));
    }
    let repeat = context.hub.pace().repeat;
    if at.elapsed() < repeat {
        return Ok(None);
    }
    let link = stored::standing(context.pool()).await?.link;
    if link.state == Some(State::CheckNeeded) {
        return Ok(None);
    }
    let unread = catalog_calls::first_unread(context.pool(), link.read_seq).await?;
    let late = context.now() - i64::try_from(repeat.as_secs())?;
    if unread.is_none_or(|at| at > late) {
        return Ok(None);
    }
    *told = Some((newest, Instant::now()));
    Ok(Some(newest))
}
