//! Sends who has which tier: the stored changes one after the other, lowest number first, then
//! the complete list, and from then on each new change.
use super::session::code;
use super::wire::{Group, Unanswered, Wire};
use super::{until, Backoff, Context};
use crate::access::billing::wire::{self as lines, Answer};
use crate::access::billing_link::Reported;
use crate::access::billing_store as stored;
use crate::store::StoreRootExt;
use anyhow::Result;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::time::Instant;

/// What billing made of a message.
enum Verdict {
    Done,
    /// Nothing was changed, or nobody knows: the same again later.
    Later,
    /// Sending the same again gives the same answer.
    Refused,
}

fn verdict(kind: &str, answer: &Result<Answer, Unanswered>) -> Verdict {
    match answer {
        Ok(answer) if answer.ok => Verdict::Done,
        Ok(answer) if matches!(answer.error(), "unavailable" | "not_ready") => Verdict::Later,
        Ok(answer) => {
            tracing::error!(kind, error = code(answer.error()), "Refused by billing");
            Verdict::Refused
        }
        Err(_) => Verdict::Later,
    }
}

fn entry(user: &str, reported: &Reported, since: Option<i64>) -> Value {
    json!({"user":user,"tier":reported.tier,"source":reported.source,
        "grant_until":reported.grant_until,"paid_until":reported.paid_until,"since":since})
}

/// One attempt to send the complete list: what was read in one moment, cut into pages.
struct List {
    id: String,
    as_of: u64,
    change: i64,
    page: u64,
    left: Vec<Value>,
}

impl List {
    async fn read(context: &Context) -> Result<Self> {
        let accounts = context
            .app
            .store
            .access_repository()
            .reported_accounts(|| u64::try_from(context.now()).unwrap_or(0))
            .await?;
        let left = accounts
            .accounts
            .iter()
            .map(|(user, reported, since)| {
                let since = since.map(i64::try_from).transpose()?;
                Ok(entry(user, reported, since))
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            id: format!("l_{}", crate::uuid()),
            as_of: accounts.as_of,
            change: accounts.newest_change,
            page: 1,
            left,
        })
    }

    /// The next page's fields and how many accounts are on it.
    fn page(&self) -> (Value, usize) {
        let mut fields = json!({"list_id":self.id,"page":self.page,"as_of":self.as_of,
            "list_change":self.change,"accounts":[],"more":false});
        // The line's own fields: `v`, `type` and the longest `id`.
        let empty = fields.to_string().len() + 128;
        let count = lines::fitting(empty, &self.left);
        fields["accounts"] = json!(self.left[..count]);
        fields["more"] = json!(count < self.left.len());
        (fields, count)
    }
}

/// Runs until the connection ends.
pub(super) async fn send(context: Context, wire: Arc<Wire>) {
    let pace = context.hub.pace();
    let mut changes = Backoff::new(pace.retry);
    let mut lists = Backoff::new(pace.retry);
    let mut list = None;
    // When a complete list is due; `None`: billing has one.
    let mut due = Some(Instant::now());
    while !wire.closed.is_cancelled() {
        match send_change(&context, &wire).await {
            Ok(Some(Verdict::Done)) => {
                changes.reset();
                continue;
            }
            Ok(Some(Verdict::Refused)) => {
                changes.reset();
                list = None;
                due = Some(Instant::now());
                continue;
            }
            Ok(Some(Verdict::Later)) => {
                until(Instant::now() + changes.wait(), &wire.closed).await;
                continue;
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(%error, "Tier changes for billing not read");
                until(Instant::now() + changes.wait(), &wire.closed).await;
                continue;
            }
        }
        let look = Instant::now() + pace.look;
        match due {
            Some(at) if at <= Instant::now() => {}
            at => {
                until(at.map_or(look, |at| at.min(look)), &wire.closed).await;
                continue;
            }
        }
        match send_page(&context, &wire, &mut list).await {
            Ok(Verdict::Done) => {
                lists.reset();
                if list.is_none() {
                    due = None;
                }
            }
            Ok(Verdict::Later) => {
                list = None;
                due = Some(Instant::now() + lists.wait());
            }
            Ok(Verdict::Refused) => {
                list = None;
                due = Some(Instant::now() + pace.refused_list);
                context
                    .alert(
                        "billing_list_refused",
                        &context.day(),
                        "critical",
                        "Billing refused the account list.",
                    )
                    .await;
            }
            Err(error) => {
                tracing::warn!(%error, "Account list for billing not read");
                list = None;
                due = Some(Instant::now() + lists.wait());
            }
        }
    }
}

/// Sends the oldest stored change and forgets it once billing has it. `None`: none waits.
async fn send_change(context: &Context, wire: &Wire) -> Result<Option<Verdict>> {
    let Some(change) = stored::next_change(context.pool()).await? else {
        return Ok(None);
    };
    let fields = json!({"change":change.change,"user":change.user_id,"tier":change.tier,
        "source":change.source,"grant_until":change.grant_until,"paid_until":change.paid_until,
        "since":change.since});
    let kind = "owner_tier";
    let verdict = verdict(kind, &wire.request(Group::Connection, kind, fields).await);
    match verdict {
        Verdict::Later => return Ok(Some(verdict)),
        Verdict::Done => {}
        // One change that billing cannot use holds up no other; the list repairs it.
        Verdict::Refused => {
            context
                .alert(
                    "billing_tier_refused",
                    &change.change.to_string(),
                    "warning",
                    "Billing refused an account change. The complete list was sent again.",
                )
                .await;
        }
    }
    stored::forget_change(context.pool(), change.change).await?;
    Ok(Some(verdict))
}

/// Sends the next page of `list`, which is read first when there is none, and leaves `None`
/// after the last page.
async fn send_page(context: &Context, wire: &Wire, list: &mut Option<List>) -> Result<Verdict> {
    let mut current = match list.take() {
        Some(list) => list,
        None => List::read(context).await?,
    };
    let (fields, count) = current.page();
    let kind = "owner_tiers";
    let verdict = verdict(kind, &wire.request(Group::Connection, kind, fields).await);
    if matches!(verdict, Verdict::Done) && count < current.left.len() {
        current.left.drain(..count);
        current.page += 1;
        *list = Some(current);
    }
    Ok(verdict)
}
