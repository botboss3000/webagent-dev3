//! How many messages an account sent to one agent, and its level's limits on them. Used when a
//! message is admitted and for the "messages left" a person sees.
use crate::*;

/// When `view`'s user last sent a message to `agent` (Unix seconds), from the newest turn
/// record of that agent; `None` when they never did.
pub async fn last_message_at(view: &Store, agent: &str) -> anyhow::Result<Option<i64>> {
    let newest: Option<String> =
        sqlx::query_scalar("SELECT key FROM docs WHERE key>=? AND key<? ORDER BY key DESC LIMIT 1")
            .bind(turn_prefix(agent))
            .bind(format!("turn:{agent};"))
            .fetch_optional(&view.pool)
            .await?;
    Ok(newest.and_then(|key| {
        key.strip_prefix(&turn_prefix(agent))?
            .get(..12)?
            .parse()
            .ok()
    }))
}

pub fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_secs()).unwrap_or(i64::MAX)
        })
}

/// Each admitted user message is logged in the sender's own records, so limits
/// also count messages posted in other users' shared conversations.
fn turn_prefix(agent: &str) -> String {
    format!("turn:{agent}:")
}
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
    sqlx::query("DELETE FROM docs WHERE key>=? AND key<?")
        .bind(&prefix)
        .bind(format!("{prefix}{:012}", unix_now() - 31 * 86_400))
        .execute(&view.pool)
        .await?;
    Ok(())
}
/// A level's 24-hour and 30-day message limits with one agent. The 24-hour one is capped by
/// the agent owner's plan (`ceilings`): its visitor ceiling for the Visitor level (widget
/// guests included), its member ceiling for every other level. Operators are never limited.
pub fn limit_windows(
    level: &crate::access::capabilities::CapabilityLevel,
    ceilings: &crate::access::OwnerLimits,
) -> [(Option<u32>, i64, &'static str); 2] {
    let ceiling = if level.id == "visitor" {
        ceilings.visitor_daily_turns
    } else {
        ceilings.member_daily_turns
    };
    [
        (
            webagent_access::run_limits::lower(level.daily_turns, ceiling),
            86_400,
            "24 hours",
        ),
        (level.monthly_turns, 30 * 86_400, "30 days"),
    ]
}

/// Refuses a new user message once the user's level cap for this agent (within the owner's
/// plan `ceilings`) is reached over the last 24 hours or 30 days, and alerts the agent's
/// `owner` (once a day, no names). Operators are never limited.
pub async fn enforce_turn_limits(
    app: &App,
    user: &str,
    agent: &str,
    owner: &str,
    level: &crate::access::capabilities::CapabilityLevel,
    ceilings: &crate::access::OwnerLimits,
) -> Result<(), ApiError> {
    let windows = limit_windows(level, ceilings);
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
