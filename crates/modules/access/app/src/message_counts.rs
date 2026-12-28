//! How many messages an account sent to one agent, and its level's limits on them. Used when a
//! message is admitted and for the "messages left" a person sees.
use crate::*;

/// When `view`'s user last sent a message to `agent` (Unix seconds), from the newest turn
/// record of that agent; `None` when they never did.
pub async fn last_message_at(view: &Store, agent: &str) -> anyhow::Result<Option<i64>> {
    nth_newest_turn(view, agent, 1).await
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

// Each admitted user message is logged in the sender's own records, so limits
// also count messages posted in other users' shared conversations.
use webagent_store_host::review_outcome::turn_prefix;

pub async fn turns_since(view: &Store, agent: &str, since: i64) -> anyhow::Result<i64> {
    // `;` sorts right after `:`, closing this agent's key range.
    Ok(
        sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key>=? AND key<?")
            .bind(format!("{}{since:012}", turn_prefix(agent)))
            .bind(format!("turn:{agent};"))
            .fetch_one(&view.pool)
            .await?,
    )
}
/// When the `nth` newest record for `agent` was written (1 is the newest); `None` with fewer.
pub async fn nth_newest_turn(view: &Store, agent: &str, nth: u32) -> anyhow::Result<Option<i64>> {
    let key: Option<String> = sqlx::query_scalar(
        "SELECT key FROM docs WHERE key>=? AND key<? ORDER BY key DESC LIMIT 1 OFFSET ?",
    )
    .bind(turn_prefix(agent))
    .bind(format!("turn:{agent};"))
    .bind(i64::from(nth.saturating_sub(1)))
    .fetch_optional(&view.pool)
    .await?;
    Ok(key.and_then(|key| {
        key.strip_prefix(&turn_prefix(agent))?
            .get(..12)?
            .parse()
            .ok()
    }))
}
/// The turn record of `message_id` for `agent`, for a caller that writes it in its own
/// transaction on the sender's database.
pub fn turn_record(agent: &str, message_id: &str) -> (String, Value) {
    let now = unix_now();
    (
        format!("{}{now:012}:{message_id}", turn_prefix(agent)),
        json!(now),
    )
}
/// Records one admitted message for the acting user; a replayed message id (or one written
/// with its message) is recorded once, and entries older than the longest window are pruned.
pub async fn record_turn(app: &App, agent: &str, message_id: &str) -> anyhow::Result<()> {
    // A message in another person's shared chat counts for its sender.
    let actor = app
        .chat_actor
        .as_deref()
        .unwrap_or(app.store.current_user_id());
    let view = app.store.for_user(actor).await?;
    let prefix = turn_prefix(agent);
    // Escape ids so `_` (as in `shared_default`) only matches itself.
    let literal = |text: &str| {
        text.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    };
    let seen: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM docs WHERE key LIKE ? ESCAPE '\\' LIMIT 1")
            .bind(format!("{}%:{}", literal(&prefix), literal(message_id)))
            .fetch_optional(&view.pool)
            .await?;
    if seen.is_none() {
        let (key, value) = turn_record(agent, message_id);
        view.put(&key, &value).await?;
    }
    forget_old_turns(&view, agent).await
}
/// Deletes `view`'s records for `agent` that are older than the longest window.
pub async fn forget_old_turns(view: &Store, agent: &str) -> anyhow::Result<()> {
    let prefix = turn_prefix(agent);
    sqlx::query("DELETE FROM docs WHERE key>=? AND key<?")
        .bind(&prefix)
        .bind(format!("{prefix}{:012}", unix_now() - 31 * 86_400))
        .execute(&view.pool)
        .await?;
    Ok(())
}
/// Refuses a new user message once the user's level cap for this agent (within the owner's
/// plan `ceilings`, which a `paying` owner's visitor number replaces) is reached over the last
/// 24 hours, 7 days or 30 days (`run_limits::turn_windows`), and alerts the agent's `owner`
/// (once a day, no names). Operators are never limited.
pub async fn enforce_turn_limits(
    app: &App,
    user: &str,
    agent: &str,
    owner: &str,
    level: &crate::access::capabilities::CapabilityLevel,
    ceilings: &crate::access::OwnerLimits,
    paying: bool,
) -> Result<(), ApiError> {
    let windows = webagent_access::run_limits::turn_windows(level, ceilings, paying);
    if level.id == "operator" || windows.iter().all(|(limit, _, _)| limit.is_none()) {
        return Ok(());
    }
    let view = app.store.for_user(user).await?;
    for (limit, span, label) in windows {
        let Some(limit) = limit else { continue };
        let used = turns_since(&view, agent, unix_now() - span).await?;
        if used >= i64::from(limit) {
            use webagent_engine::usage_ledger as ledger;
            if let Err(error) = ledger::raise_owner_alert(
                &app.store.app_pool,
                owner,
                &ledger::agent_alert(ledger::ALERT_LEVEL_LIMITS, agent),
                ledger::day(unix_now() as u64),
                100,
                0,
            )
            .await
            {
                tracing::warn!("Owner alert not raised: {error}");
            }
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                format!(
                    "Message limit reached: {} allows {limit} message{} per {label} with this agent. Try again later.",
                    level.name,
                    if limit == 1 { "" } else { "s" }
                ),
            ));
        }
    }
    Ok(())
}
