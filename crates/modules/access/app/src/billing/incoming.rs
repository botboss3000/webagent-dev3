//! What the app does with each of billing's messages. Every answer is given only after the
//! change is stored; a storage fault is `unavailable`, and billing sends the same again.
use super::Context;
use crate::access::billing::messages::{self, Message};
use crate::access::billing::wire::{Body, Refusal};
use crate::access::billing_store::{self as stored, Reference};
use crate::access::repository::{PaidAnswer, PaidResult, PaidSource};
use crate::phase3_api::PAID_END_DUE;
use crate::store::StoreRootExt;
use anyhow::Result;
use serde_json::{json, Value};
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts_host::AccountsStore;
use webagent_notifications_host_storage::UserNotices;
use webagent_usage::catalog_calls::{self, Page};

/// The owner's last plan summary, in their own database.
pub(super) const SUMMARY: &str = "billing_plan_summary";

type Outcome = Result<Value, Refusal>;

/// Answers one request of billing's.
pub(super) async fn handle(context: &Context, kind: &str, body: &Body) -> Outcome {
    let handled = match messages::read(kind, body)? {
        Message::ReadUsage {
            after,
            after_call_id,
        } => read_usage(context, after, after_call_id.as_deref()).await,
        Message::Offers(offers) => stored::set_offers(context.pool(), &offers.to_string())
            .await
            .map(|new| Ok(result(new))),
        Message::CatalogAccess {
            user,
            allowed,
            reason,
        } => set_catalog_access(context, &user, allowed, reason).await,
        Message::GrantTier {
            user,
            tier,
            until,
            reference,
        } => {
            let grant = PaidSource {
                tier,
                until,
                reference,
            };
            grant_tier(context, &user, &grant).await
        }
        Message::EndGrant { user, reference } => end_grant(context, &user, &reference).await,
        Message::PlanSummary {
            user,
            as_of,
            summary,
        } => set_plan_summary(context, &user, as_of, &summary).await,
        Message::Notice {
            user,
            kind,
            severity,
            reference,
        } => add_notice(context, &user, &kind, &severity, &reference).await,
        Message::Alert {
            kind,
            severity,
            reference,
            details,
        } => add_admin_alert(context, &kind, &severity, &reference, &details).await,
    };
    handled.unwrap_or_else(|error| {
        tracing::warn!(kind, %error, "Billing's message not stored");
        Err(Refusal::unavailable())
    })
}

/// `applied`, or `unchanged` when nothing was written.
fn result(new: bool) -> Value {
    json!({"result":if new { "applied" } else { "unchanged" }})
}

/// Whether `user` is an account that can have a plan: a guest has none.
async fn person(context: &Context, user: &str) -> Result<bool> {
    let account = context.app.store.account_by_id(user).await?;
    Ok(account.is_some_and(|account| account["role"] != "guest"))
}

async fn read_usage(context: &Context, after: i64, after_call_id: Option<&str>) -> Result<Outcome> {
    // Confirms first: the answer says that the app has stored the position.
    if !stored::confirm(context.pool(), after, after_call_id, context.now()).await? {
        return Ok(Err(Refusal::new("position_lost")));
    }
    Ok(
        match catalog_calls::page(context.pool(), after, after_call_id).await? {
            Page::Rows {
                rows,
                more,
                newest_seq,
            } => Ok(json!({"rows":rows,"more":more,"newest_seq":newest_seq})),
            // Gone since the line above: the next request finds that too.
            Page::PositionLost => Err(Refusal::unavailable()),
        },
    )
}

async fn set_catalog_access(
    context: &Context,
    user: &str,
    allowed: bool,
    reason: &str,
) -> Result<Outcome> {
    if context.app.store.account_by_id(user).await?.is_none() {
        return Ok(Err(Refusal::new("unknown_user")));
    }
    let now = context.now();
    let new = stored::set_switch(context.pool(), user, allowed, reason, now).await?;
    let mut answer = result(new);
    answer["allowed"] = json!(allowed);
    Ok(Ok(answer))
}

/// The answer to a paid grant or its end, or why it is refused.
fn paid(answer: PaidAnswer) -> Outcome {
    let refused = match answer.result {
        PaidResult::Applied | PaidResult::Unchanged => {
            let mut fields = result(answer.result == PaidResult::Applied);
            fields["tier"] = json!(answer.tier);
            fields["paid_reference"] = json!(answer.paid.map(|paid| paid.reference));
            return Ok(fields);
        }
        PaidResult::TierNotGrantable => "tier_not_grantable",
        PaidResult::BadUntil => "bad_until",
        PaidResult::ReferenceConflict => "reference_conflict",
    };
    Err(Refusal::new(refused))
}

async fn grant_tier(context: &Context, user: &str, grant: &PaidSource) -> Result<Outcome> {
    if !person(context, user).await? {
        return Ok(Err(Refusal::new("unknown_user")));
    }
    let store = &context.app.store;
    let now = u64::try_from(context.now())?;
    let _guard = context.app.gate.lock().await;
    let judged = store
        .access_repository()
        .judge_paid_grant(user, grant, now)
        .await?;
    if judged == PaidResult::Applied {
        // First, so that a crash after the write cannot leave a grant that nobody ends.
        webagent_engine::due::earlier(context.pool(), user, PAID_END_DUE, grant.until).await?;
    }
    let answer = store.apply_paid_grant(user, grant, now).await?;
    if answer.result == PaidResult::Applied {
        webagent_engine::due::set(context.pool(), user, PAID_END_DUE, Some(grant.until)).await?;
    }
    Ok(paid(answer).map(|mut fields| {
        fields["until"] = json!(grant.until);
        fields
    }))
}

async fn end_grant(context: &Context, user: &str, reference: &str) -> Result<Outcome> {
    if !person(context, user).await? {
        return Ok(Err(Refusal::new("unknown_user")));
    }
    let now = u64::try_from(context.now())?;
    let _guard = context.app.gate.lock().await;
    let answer = context
        .app
        .store
        .end_paid_grant(user, reference, now)
        .await?;
    if answer.result == PaidResult::Applied {
        webagent_engine::due::set(context.pool(), user, PAID_END_DUE, None).await?;
    }
    Ok(paid(answer))
}

async fn set_plan_summary(
    context: &Context,
    user: &str,
    as_of: i64,
    summary: &Value,
) -> Result<Outcome> {
    if !person(context, user).await? {
        return Ok(Err(Refusal::new("unknown_user")));
    }
    // Only this connection writes it, one message after the other.
    let store = context.app.store.for_user(user).await?;
    let known = store.get(SUMMARY).await?;
    if known
        .as_ref()
        .and_then(|known| known["as_of"].as_i64())
        .is_some_and(|known| known > as_of)
    {
        return Ok(Ok(json!({"result":"stale"})));
    }
    // Two databases: written first, and also for a summary that is there already, so billing's
    // repeat after a crash between the two repairs it.
    let blocked = summary["purchases_blocked"] == true;
    stored::set_purchases_blocked(context.pool(), user, blocked).await?;
    if let Some(mut known) = known {
        known["as_of"] = json!(as_of);
        if known == *summary {
            return Ok(Ok(result(false)));
        }
    }
    store.put(SUMMARY, summary).await?;
    Ok(Ok(result(true)))
}

async fn add_notice(
    context: &Context,
    user: &str,
    kind: &str,
    severity: &str,
    reference: &str,
) -> Result<Outcome> {
    if !person(context, user).await? {
        return Ok(Err(Refusal::new("unknown_user")));
    }
    let Some((known, text)) = messages::notice(kind) else {
        return Ok(Err(Refusal::new("unknown_kind")));
    };
    if known != severity {
        return Ok(Err(Refusal::field("severity")));
    }
    let digest = webagent_configuration::digest(&json!([user, kind, severity]));
    let mut db = context.pool().acquire().await?;
    match stored::reference(&mut db, reference, &digest).await? {
        Reference::New => {}
        Reference::Same => return Ok(Ok(json!({"result":"duplicate"}))),
        Reference::Other => return Ok(Err(Refusal::new("reference_conflict"))),
    }
    drop(db);
    // Two databases: the notification carries the reference itself, so that a repeat after a
    // crash between the two steps adds no second one.
    let own = context.app.store.for_user(user).await?;
    own.add_notice_once(reference, &format!("billing_{kind}"), severity, text)
        .await?;
    let mut db = context.pool().acquire().await?;
    stored::handled(&mut db, reference, kind, user, &digest, context.now()).await?;
    Ok(Ok(result(true)))
}

async fn add_admin_alert(
    context: &Context,
    kind: &str,
    severity: &str,
    reference: &str,
    details: &Value,
) -> Result<Outcome> {
    let Some((known, text)) = messages::alert(kind) else {
        return Ok(Err(Refusal::new("unknown_kind")));
    };
    if known != severity {
        return Ok(Err(Refusal::field("severity")));
    }
    let digest = webagent_configuration::digest(&json!([kind, severity, details]));
    let user = details["user"].as_str().unwrap_or_default();
    let now = context.now();
    let mut tx = context.pool().begin_with("BEGIN IMMEDIATE").await?;
    match stored::reference(&mut tx, reference, &digest).await? {
        Reference::New => {}
        Reference::Same => return Ok(Ok(json!({"result":"duplicate"}))),
        Reference::Other => return Ok(Err(Refusal::new("reference_conflict"))),
    }
    webagent_notifications::alerts::insert(
        &mut tx,
        &format!("billing_{kind}"),
        severity,
        &messages::with_details(text, details),
        now,
    )
    .await?;
    stored::handled(&mut tx, reference, kind, user, &digest, now).await?;
    tx.commit().await?;
    Ok(Ok(result(true)))
}
