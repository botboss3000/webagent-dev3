//! What `app.db` keeps about the private billing service, and what follows from it for a model
//! call: whose balance pays, whether the payer's agents may start a catalog call now, and whether
//! that call is charged (docs/billing.md). The API process owns the connection and writes these
//! tables; the loop process only reads them. The rules here are pure: time and rows are given.
use crate::repository::TierSources;
use crate::storage::{RecordCodec, Repository};
use crate::{Principal, Tier};
use anyhow::{anyhow, bail, Result};
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{sqlite::SqliteRow, Row, SqlitePool};
use webagent_accounts::TierChange;
use webagent_configuration::designer::AGENT as DESIGNER;

/// Creates the billing tables with the one `billing_link` row, and the tier index and tier
/// changes beside the accounts. Runs before the first access read in each process.
///
/// `newest_change` is the number an earlier release counted with; only the counter beside the
/// accounts goes on from there.
/// `accounts`: the pool that holds the account records, for the tier changes kept beside them.
pub async fn schema(pool: &SqlitePool, accounts: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS billing_link(
            id INTEGER PRIMARY KEY CHECK(id=1),
            switched_on INTEGER NOT NULL DEFAULT 0,
            alert_after INTEGER NOT NULL DEFAULT 10,
            pause_after INTEGER NOT NULL DEFAULT 60,
            first_connected_at INTEGER,
            billing_id TEXT, state TEXT, check_reason TEXT, charging_since INTEGER,
            prices_revision INTEGER NOT NULL DEFAULT 0,
            last_contact_at INTEGER, lost_at INTEGER, check_needed_at INTEGER,
            clock_floor INTEGER,
            newest_change INTEGER NOT NULL DEFAULT 0,
            read_seq INTEGER NOT NULL DEFAULT 0, read_call_id TEXT,
            alerted INTEGER NOT NULL DEFAULT 0,
            offers TEXT);
        INSERT OR IGNORE INTO billing_link(id) VALUES(1);
        CREATE TABLE IF NOT EXISTS billing_catalog_access(
            user_id TEXT PRIMARY KEY, allowed INTEGER NOT NULL, reason TEXT NOT NULL,
            updated_at INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS billing_purchases_blocked(user_id TEXT PRIMARY KEY);
        CREATE TABLE IF NOT EXISTS billing_applied(
            reference TEXT PRIMARY KEY, kind TEXT NOT NULL, user_id TEXT NOT NULL,
            digest TEXT NOT NULL, applied_at INTEGER NOT NULL) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS billing_applied_at ON billing_applied(applied_at);",
    )
    .execute(pool)
    .await?;
    let (newest, connected): (i64, bool) = sqlx::query_as(
        "SELECT newest_change,first_connected_at IS NOT NULL FROM billing_link WHERE id=1",
    )
    .fetch_one(pool)
    .await?;
    webagent_accounts::ensure_tier_tables(accounts, newest, connected).await
}

/// Why a payer's agents may not start a catalog call.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum CatalogReason {
    /// The plan has no catalog models, or an administrator switched them off.
    NotIncluded,
    /// Billing: the payer never had an allowance or credit.
    NoBalance,
    /// Billing: the payer's allowance and credit are used up.
    UsedUp,
    /// Billing has not answered, or has not read the calls, for too long.
    BillingAway,
    /// The model is for administrators' agents only.
    AdminsOnly,
}

/// What billing said it is doing, as last stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Waiting,
    Charging,
    CheckNeeded,
}

impl State {
    /// The state billing calls `name`.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        [Self::Waiting, Self::Charging, Self::CheckNeeded]
            .into_iter()
            .find(|state| state.name() == name)
    }
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Charging => "charging",
            Self::CheckNeeded => "check_needed",
        }
    }
}

/// Where the connection to billing stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Situation {
    /// This installation never connected: billing plays no part.
    OffNever,
    /// It connected before and is switched off now.
    OffNow,
    /// It connected before and is switched on, reachable or not.
    On,
}

/// The part of the `billing_link` row the rules read. Times are Unix seconds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Link {
    pub switched_on: bool,
    /// Minutes without progress after which catalog models pause.
    pub pause_after: i64,
    pub first_connected_at: Option<i64>,
    pub state: Option<State>,
    /// When billing began to charge; it stays when billing is switched off later.
    pub charging_since: Option<i64>,
    pub lost_at: Option<i64>,
    pub check_needed_at: Option<i64>,
    /// Calls that finished before this count from it ([`Self::clock_start`]).
    pub clock_floor: Option<i64>,
    /// The last recorded call billing has confirmed.
    pub read_seq: i64,
}

/// Billing's own switch for one payer (`billing_catalog_access`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Switch {
    pub allowed: bool,
    /// Read only when not `allowed`.
    pub reason: CatalogReason,
}

/// The columns [`Link::of`] and [`Switch::of`] read, of `billing_link` as `l` and
/// `billing_catalog_access` as `b`.
pub(crate) const COLUMNS: &str = "l.switched_on,l.pause_after,l.first_connected_at,l.state,
    l.charging_since,l.lost_at,l.check_needed_at,l.clock_floor,l.read_seq,b.allowed AS switch_allowed,b.reason AS switch_reason";

impl Link {
    pub(crate) fn of(row: &SqliteRow) -> Result<Self> {
        Ok(Self {
            switched_on: row.try_get::<i64, _>("switched_on")? != 0,
            pause_after: row.try_get("pause_after")?,
            first_connected_at: row.try_get("first_connected_at")?,
            state: row
                .try_get::<Option<&str>, _>("state")?
                .map(|name| State::named(name).ok_or_else(|| anyhow!("Unknown billing state")))
                .transpose()?,
            charging_since: row.try_get("charging_since")?,
            lost_at: row.try_get("lost_at")?,
            check_needed_at: row.try_get("check_needed_at")?,
            clock_floor: row.try_get("clock_floor")?,
            read_seq: row.try_get("read_seq")?,
        })
    }

    #[must_use]
    pub fn situation(&self) -> Situation {
        match (self.first_connected_at, self.switched_on) {
            (None, _) => Situation::OffNever,
            (Some(_), false) => Situation::OffNow,
            (Some(_), true) => Situation::On,
        }
    }

    fn on(&self) -> bool {
        self.situation() == Situation::On
    }

    /// Whether calls made now are billing's to judge: the same for every payer.
    #[must_use]
    pub fn billable(&self) -> bool {
        self.on() && matches!(self.state, Some(State::Charging | State::CheckNeeded))
    }

    /// Whether bridge models are closed to everyone but administrators: from the start of
    /// charging on, also while billing is switched off again. Their subscriptions are the
    /// installation's own, so nobody may be charged for them.
    #[must_use]
    pub fn bridges_closed(&self) -> bool {
        self.billable() || self.charging_since.is_some()
    }

    /// Whether Free stays off whatever its tier says: billing was connected before, and charges
    /// nobody now.
    #[must_use]
    pub fn free_stays_off(&self) -> bool {
        match self.situation() {
            Situation::OffNever => false,
            Situation::OffNow => true,
            Situation::On => self.state == Some(State::Waiting),
        }
    }

    /// Since when billing makes no progress: the earliest of the lost connection, the state
    /// "check needed" and the oldest billable call it has not confirmed (`unconfirmed`, its
    /// finish time). `None`: all is well.
    #[must_use]
    pub fn clock_start(&self, unconfirmed: Option<i64>) -> Option<i64> {
        let unconfirmed = unconfirmed.map(|at| at.max(self.clock_floor.unwrap_or(at)));
        [self.lost_at, self.check_needed_at, unconfirmed]
            .into_iter()
            .flatten()
            .min()
    }

    /// Whether catalog models pause at `now` because billing makes no progress.
    #[must_use]
    pub fn paused(&self, now: i64, unconfirmed: Option<i64>) -> bool {
        self.on()
            && self.state != Some(State::Waiting)
            && self
                .clock_start(unconfirmed)
                .is_some_and(|start| now.saturating_sub(start) >= self.pause_after * 60)
    }
}

impl Switch {
    pub(crate) fn of(row: &SqliteRow) -> Result<Option<Self>> {
        let Some(allowed) = row.try_get::<Option<i64>, _>("switch_allowed")? else {
            return Ok(None);
        };
        let allowed = allowed != 0;
        let reason = match row.try_get::<&str, _>("switch_reason")? {
            "used_up" => CatalogReason::UsedUp,
            "no_balance" => CatalogReason::NoBalance,
            _ if allowed => CatalogReason::NoBalance,
            _ => bail!("Unknown billing switch reason"),
        };
        Ok(Some(Self { allowed, reason }))
    }
}

/// Who pays for `agent`'s catalog calls: its owner, whoever chats. Only the built-in Designer is
/// paid by the person it works for (`requester`; `None` for a guest), so it has no payer without
/// one and its owner never pays instead.
#[must_use]
pub fn payer<'a>(agent: &str, owner: &'a str, requester: Option<&'a str>) -> Option<&'a str> {
    if agent == DESIGNER {
        requester.filter(|requester| !requester.is_empty())
    } else {
        Some(owner)
    }
}

/// The payer's account as [`owner_catalog`] reads it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PayerAccount<'a> {
    pub tier_id: &'a str,
    /// `tier_id` and the tiers ranked below it (`account_ladder::inherited`).
    pub tiers: &'a [String],
    pub tier: Option<&'a Tier>,
    /// The administrator's own setting for the account.
    pub own: Option<bool>,
    pub paid_until: Option<u64>,
}

/// The account's own catalog setting and the end of its paid grant, from its stored state.
pub(crate) fn account_values(account: &Value) -> (Option<bool>, Option<u64>) {
    (
        account["catalog_models"].as_bool(),
        account["paid"]["until"].as_u64(),
    )
}

/// Whether the payer's agents may use catalog models, and what a call means for the payer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OwnerCatalog {
    /// The plan, settings and balance allow catalog models: asked when a model is chosen.
    pub included: bool,
    /// A catalog call may start now: `included`, and billing is not away for too long.
    pub allowed: bool,
    /// Why not, when not `allowed`.
    pub reason: Option<CatalogReason>,
    /// Billing is connected and charging: calls are recorded for it, whoever the payer is.
    pub billable: bool,
    /// The payer is charged for the call (never an administrator).
    pub charged: bool,
    /// The payer has a paid plan running or a balance.
    pub paying: bool,
    /// The payer is an administrator.
    pub administrator: bool,
    /// Bridge models are for administrators only now ([`Link::bridges_closed`]).
    pub bridges_closed: bool,
}

impl OwnerCatalog {
    /// Whether a catalog model is closed to the payer whatever they pay: one marked
    /// `administrators_only`, and a `bridge` one while those are closed.
    #[must_use]
    pub fn closes(&self, administrators_only: bool, bridge: bool) -> bool {
        !self.administrator && (administrators_only || (bridge && self.bridges_closed))
    }

    /// The answer where nobody can pay ([`payer`] gives none).
    pub(crate) fn nobody(link: &Link) -> Self {
        Self {
            reason: Some(CatalogReason::NotIncluded),
            billable: link.billable(),
            bridges_closed: link.bridges_closed(),
            ..Self::default()
        }
    }
}

/// The one rule for a payer's catalog models at `now`. In this order: an administrator always
/// may; the administrator's own setting for the account; billing's switch while it is on; Free
/// stays off while billing charges nobody; the tier's default. Whoever may then still waits while
/// billing makes no progress ([`Link::paused`]), which comes last so that nobody without catalog
/// models reads that they come back by themselves.
pub(crate) fn owner_catalog(
    payer: PayerAccount<'_>,
    link: &Link,
    switch: Option<Switch>,
    now: u64,
    unconfirmed: Option<i64>,
) -> OwnerCatalog {
    let billable = link.billable();
    if payer.tier_id == crate::ADMINISTRATOR_TIER {
        return OwnerCatalog {
            included: true,
            allowed: true,
            billable,
            administrator: true,
            bridges_closed: link.bridges_closed(),
            ..OwnerCatalog::default()
        };
    }
    let switch = switch.filter(|_| link.on());
    let above_free = payer.tier_id != crate::FREE_TIER
        && payer.tiers.iter().any(|tier| tier == crate::FREE_TIER);
    let (included, refusal) = match (payer.own, switch) {
        (Some(own), _) => (own, CatalogReason::NotIncluded),
        (None, Some(switch)) => (switch.allowed, switch.reason),
        (None, None) => (
            (above_free || !link.free_stays_off())
                && payer
                    .tier
                    .is_some_and(|tier| tier.owner_limits.catalog_models != Some(false)),
            // Billing keeps no switch for somebody who never had a plan or credit. Once it
            // charges, buying either is what opens catalog models to them.
            if billable {
                CatalogReason::NoBalance
            } else {
                CatalogReason::NotIncluded
            },
        ),
    };
    let paused = included && link.paused(i64::try_from(now).unwrap_or(i64::MAX), unconfirmed);
    OwnerCatalog {
        included,
        allowed: included && !paused,
        reason: if paused {
            Some(CatalogReason::BillingAway)
        } else {
            (!included).then_some(refusal)
        },
        billable,
        charged: billable,
        paying: billable
            && (payer.paid_until.is_some_and(|until| until > now)
                || switch.is_some_and(|switch| switch.allowed)),
        administrator: false,
        bridges_closed: link.bridges_closed(),
    }
}

/// [`owner_catalog`] with the oldest billable call billing has not confirmed. That is one more
/// read, made only where it can change the answer: calls are charged to the payer and would
/// start now.
pub(crate) async fn owner_catalog_now(
    pool: &SqlitePool,
    payer: PayerAccount<'_>,
    link: &Link,
    switch: Option<Switch>,
    now: u64,
) -> Result<OwnerCatalog> {
    let answer = owner_catalog(payer, link, switch, now, None);
    if !answer.allowed || !answer.charged {
        return Ok(answer);
    }
    let unconfirmed = webagent_usage::catalog_calls::first_unconfirmed(pool, link.read_seq).await?;
    Ok(owner_catalog(payer, link, switch, now, unconfirmed))
}

/// An account's tier as billing hears it, for one moment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reported {
    /// The highest tier in force; `free` for everything not ranked above Free.
    pub tier: String,
    /// `grant` (chosen by an administrator), `paid`, `both` or `none`; an administrator is
    /// always `grant`.
    pub source: &'static str,
    /// The end of the administrator's grant, while it is in force and has one.
    pub grant_until: Option<u64>,
    /// The end of the paid grant, while it is in force.
    pub paid_until: Option<u64>,
}

impl Reported {
    /// This as a change that took effect at `since`.
    pub(crate) fn since(self, since: u64) -> TierChange {
        TierChange {
            tier: self.tier,
            source: self.source,
            grant_until: self.grant_until,
            paid_until: self.paid_until,
            since,
        }
    }
}

/// What `sources` give at `at`, worked out from the grants in force then and never from the
/// stored tier, which can lag behind a grant that ended.
pub fn reported(sources: &TierSources, policy: &Value, at: u64) -> Result<Reported> {
    let grant = (sources.admin_until.is_none_or(|until| until > at)
        && crate::account_ladder::above_free(policy, &sources.admin_tier)?)
    .then_some(sources.admin_tier.as_str());
    let paid = match &sources.paid {
        Some(paid) if paid.until > at && crate::account_ladder::above_free(policy, &paid.tier)? => {
            Some(paid)
        }
        _ => None,
    };
    let (tier, source) = match (grant, paid) {
        (Some(crate::ADMINISTRATOR_TIER), _) => (crate::ADMINISTRATOR_TIER, "grant"),
        (Some(grant), Some(paid)) => (
            crate::account_ladder::higher(policy, grant, &paid.tier)?,
            "both",
        ),
        (Some(grant), None) => (grant, "grant"),
        (None, Some(paid)) => (paid.tier.as_str(), "paid"),
        (None, None) => (crate::FREE_TIER, "none"),
    };
    Ok(Reported {
        tier: tier.to_owned(),
        source,
        grant_until: grant.and(sources.admin_until),
        paid_until: paid.map(|paid| paid.until),
    })
}

/// Whether `offers` (billing's last message with what is for sale) offers `user` anything.
fn offered(offers: Option<&str>, user: &str) -> bool {
    let Some(offers) = offers.and_then(|text| serde_json::from_str::<Value>(text).ok()) else {
        return false;
    };
    let for_sale = offers["offers"]
        .as_array()
        .is_some_and(|list| !list.is_empty());
    let buyer = match &offers["buyers"] {
        Value::Null => true,
        Value::Array(buyers) => buyers.iter().any(|buyer| buyer == user),
        _ => false,
    };
    for_sale && buyer
}

impl<C: RecordCodec> Repository<'_, C> {
    /// Whether the agents `owner` pays for may use catalog models now, without an agent or a
    /// person asking: the same rule as `LiveAccess::owner_catalog`.
    pub async fn owner_catalog(&self, owner: &str) -> Result<OwnerCatalog> {
        let account = self
            .account_by_id(owner)
            .await?
            .ok_or_else(|| anyhow!("Account not found"))?;
        let tier_id = Principal::from_account(&account)?.tier_id;
        let policy = self.read_access_policy()?;
        let row = sqlx::query(&format!(
            "SELECT {COLUMNS} FROM billing_link l
            LEFT JOIN billing_catalog_access b ON b.user_id=? WHERE l.id=1"
        ))
        .bind(owner)
        .fetch_one(self.app_pool)
        .await?;
        let (own, paid_until) = account_values(&account);
        owner_catalog_now(
            self.app_pool,
            PayerAccount {
                tier_id: &tier_id,
                tiers: &crate::account_ladder::inherited(&policy, &tier_id),
                tier: crate::account_ladder::effective(&policy, &tier_id)
                    .ok()
                    .as_ref(),
                own,
                paid_until,
            },
            &Link::of(&row)?,
            Switch::of(&row)?,
            crate::repository::unix_now(),
        )
        .await
    }
    /// What billing said about single accounts, for administrators: its switch for catalog models
    /// (`catalog_access`: by account, whether it allows them and else why not) and who may not buy
    /// (`purchases_blocked`).
    pub async fn billing_marks(&self) -> Result<Value> {
        let switches: Vec<(String, bool, String)> =
            sqlx::query_as("SELECT user_id,allowed,reason FROM billing_catalog_access")
                .fetch_all(self.app_pool)
                .await?;
        let blocked: Vec<String> =
            sqlx::query_scalar("SELECT user_id FROM billing_purchases_blocked ORDER BY user_id")
                .fetch_all(self.app_pool)
                .await?;
        let switches: serde_json::Map<String, Value> = switches
            .into_iter()
            .map(|(user, allowed, reason)| {
                let reason = (!allowed).then_some(reason);
                (user, json!({"allowed":allowed,"reason":reason}))
            })
            .collect();
        Ok(json!({"catalog_access":switches,"purchases_blocked":blocked}))
    }
    /// Whether `user` can buy something from billing now. Never says who else can.
    pub async fn can_buy(&self, user: &str) -> Result<bool> {
        let (offers, blocked): (Option<String>, bool) = sqlx::query_as(
            "SELECT offers,EXISTS(SELECT 1 FROM billing_purchases_blocked WHERE user_id=?)
            FROM billing_link WHERE id=1",
        )
        .bind(user)
        .fetch_one(self.app_pool)
        .await?;
        Ok(!blocked && offered(offers.as_deref(), user))
    }
}

#[cfg(test)]
#[path = "billing_link_tests.rs"]
mod tests;
