//! Application-wide records for who people are, what their tier permits, and
//! which agents they may use. Conversations themselves belong to user storage.
use crate::storage::{RecordCodec, Repository};
use crate::{self as access, AccountStatus, Principal, Relationship, Role, Tier};
use anyhow::{anyhow, bail, Result};
use serde_json::{json, Value};
use sqlx::Row;
use webagent_accounts::groups::AccountsId;
pub use webagent_accounts::TierRow;

fn account_view(value: &Value) -> Result<Value> {
    let principal = Principal::from_account(value)?;
    Ok(
        json!({"user_id":principal.user_id,"username":value["username"],
        "status":principal.status,"role":principal.role,
        "tier_id":principal.tier_id,"tier_until":value["tier_until"],
        "granted_tier":value["granted_tier"],"paid_until":value["paid"]["until"],
        "catalog_models":value["catalog_models"],
        "access_revision":principal.access_revision}),
    )
}
pub(crate) fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or(u64::MAX)
}

/// A paid grant as stored on the account (plus tier 3.8).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaidSource {
    pub tier: String,
    pub until: u64,
    pub reference: String,
}

/// Starts the refusal of a level save while accounts cannot be read; their ids follow.
pub const UNREADABLE_ACCOUNTS: &str = "Nothing was saved. Accounts that cannot be read: ";

/// An account's tier sources: the administrator's choice (with its end), the paid grant and
/// the catalog switch. The account's tier is derived from them by the one writer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TierSources {
    pub status: AccountStatus,
    pub admin_tier: String,
    pub admin_until: Option<u64>,
    pub paid: Option<PaidSource>,
    pub catalog_models: Option<bool>,
}

impl TierSources {
    /// The sources of a stored account (its state view).
    pub fn of(account: &Value) -> Result<Self> {
        let principal = Principal::from_account(account)?;
        let paid = &account["paid"];
        Ok(Self {
            status: principal.status,
            admin_tier: account["granted_tier"]
                .as_str()
                .filter(|tier| access::valid_id(tier))
                .map_or(principal.tier_id, str::to_owned),
            admin_until: account["tier_until"].as_u64(),
            paid: match (
                paid["tier"].as_str(),
                paid["until"].as_u64(),
                paid["reference"].as_str(),
            ) {
                (Some(tier), Some(until), Some(reference)) => Some(PaidSource {
                    tier: tier.to_owned(),
                    until,
                    reference: reference.to_owned(),
                }),
                _ => None,
            },
            catalog_models: account["catalog_models"].as_bool(),
        })
    }
    /// Removes the grants that have ended by `now`: the administrator's (back to Free) and the
    /// paid one.
    fn end_by(&mut self, now: u64) {
        if self.admin_until.is_some_and(|until| until <= now) {
            self.admin_tier = access::FREE_TIER.to_owned();
            self.admin_until = None;
        }
        if self.paid.as_ref().is_some_and(|paid| paid.until <= now) {
            self.paid = None;
        }
    }
    /// The ends that have passed by `now`, oldest first, each once.
    fn passed_ends(&self, now: u64) -> Vec<u64> {
        let mut ends: Vec<u64> = [self.admin_until, self.paid.as_ref().map(|paid| paid.until)]
            .into_iter()
            .flatten()
            .filter(|end| *end <= now)
            .collect();
        ends.sort_unstable();
        ends.dedup();
        ends
    }
}

/// The accounts above Free at one moment ([`Repository::reported_accounts`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReportedAccounts {
    pub as_of: u64,
    pub newest_change: i64,
    /// The account, what holds it, and since when (`None`: not known).
    pub accounts: Vec<(String, crate::billing_link::Reported, Option<u64>)>,
}

/// What becomes of a paid grant billing sends, or of its end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaidResult {
    Applied,
    /// The account already holds exactly this.
    Unchanged,
    TierNotGrantable,
    BadUntil,
    /// The grant in force has this reference with another tier or end.
    ReferenceConflict,
}

/// The answer to a paid grant or its end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PaidAnswer {
    pub result: PaidResult,
    /// The account's tier now; empty for a refusal, which reads and changes nothing.
    pub tier: String,
    /// The paid grant in force now.
    pub paid: Option<PaidSource>,
}

impl PaidAnswer {
    fn of(result: PaidResult, written: Result<(Value, TierSources)>, now: u64) -> Result<Self> {
        if !matches!(result, PaidResult::Applied | PaidResult::Unchanged) {
            return Ok(Self {
                result,
                tier: String::new(),
                paid: None,
            });
        }
        let (account, sources) = written?;
        Ok(Self {
            result,
            tier: account["tier_id"].as_str().unwrap_or_default().to_owned(),
            paid: sources.paid.filter(|paid| paid.until > now),
        })
    }
}

/// `grant` against the sources in force. The same grant again comes first: it stays what it is
/// even when the tiers were changed since.
fn judged(
    policy: &Value,
    sources: &TierSources,
    grant: &PaidSource,
    now: u64,
) -> Result<PaidResult> {
    let same = sources
        .paid
        .as_ref()
        .filter(|paid| paid.reference == grant.reference);
    // A broken ladder is a fault of storage, not a tier that cannot be given.
    access::account_ladder::order(policy)?;
    Ok(if same == Some(grant) {
        PaidResult::Unchanged
    } else if access::account_ladder::grantable(policy, &grant.tier).is_err() {
        PaidResult::TierNotGrantable
    } else if grant.until <= now || grant.until > access::account_ladder::LATEST_TIER_END {
        PaidResult::BadUntil
    } else if same.is_some() {
        PaidResult::ReferenceConflict
    } else {
        PaidResult::Applied
    })
}

/// The plain index row of an account on `tier_id` with `sources` (`None`: Free or lower, which is
/// not indexed), without a time of change.
fn tier_row(
    policy: &Value,
    id: &str,
    tier_id: &str,
    sources: &TierSources,
) -> Result<Option<TierRow>> {
    Ok(
        crate::account_ladder::above_free(policy, tier_id)?.then(|| TierRow {
            user_id: id.to_owned(),
            tier_id: tier_id.to_owned(),
            admin_tier: sources.admin_tier.clone(),
            grant_until: sources.admin_until,
            paid_tier: sources.paid.as_ref().map(|paid| paid.tier.clone()),
            paid_until: sources.paid.as_ref().map(|paid| paid.until),
            since: None,
        }),
    )
}

/// `grant` when the administrator's choice is above Free, `paid` when a paid grant is active,
/// `both`, or `none`.
pub fn source_of(admin_tier: &str, paid_active: bool) -> &'static str {
    let grant = admin_tier != access::FREE_TIER && admin_tier != access::ANONYMOUS_TIER;
    match (grant, paid_active) {
        (true, true) => "both",
        (true, false) => "grant",
        (false, true) => "paid",
        (false, false) => "none",
    }
}

/// The events of [`Repository::access_audit`] that account changes write, in the accounts' database.
pub(crate) const ACCOUNT_EVENTS: &str =
    "'account_created','account_access_changed','tier_changed',\
    'profile_updated','password_changed'";
/// The others, in the application database.
pub(crate) const OTHER_EVENTS: &str = "'agent_membership_changed','agent_status_changed',\
    'agent_tool_permissions_changed','agent_tool_callers_changed',\
    'agent_ability_permissions_changed','outside_connection_created','outside_connection_ended',\
    'client_person_changed'";

/// The agent's own record names the same owner as the directory.
fn owner_agrees(agent: &str, owner: &str, metadata: &Value) -> Result<()> {
    if metadata["owner_id"].as_str() != Some(owner)
        && !(agent == "shared_default" && owner == "admin" && metadata["owner_id"].is_null())
    {
        bail!("Agent owner conflict");
    }
    Ok(())
}

impl<C: RecordCodec> Repository<'_, C> {
    /// The newest changes of accounts and access, at most `limit` (1 to 200), newest first.
    ///
    /// Each database gives its newest entries by their number; time then orders both together
    /// (equal times: by number, account changes first). So after the clock was set back, a
    /// recent entry can be missing from the list or stand too low. `seq` numbers the entries of
    /// one database only: two entries of this list can have the same one, never use it as a key.
    pub async fn access_audit(&self, limit: u32) -> Result<Vec<Value>> {
        if limit == 0 || limit > 200 {
            bail!("Invalid audit limit");
        }
        let mut rows = Vec::new();
        for (pool, kinds, of_accounts) in [
            (self.accounts_pool, ACCOUNT_EVENTS, true),
            (self.app_pool, OTHER_EVENTS, false),
        ] {
            let found = sqlx::query(&format!(
                "SELECT at,seq,kind,payload FROM events
                WHERE session_id='' AND kind IN ({kinds}) ORDER BY seq DESC LIMIT ?"
            ))
            .bind(i64::from(limit))
            .fetch_all(pool)
            .await?;
            rows.extend(found.into_iter().map(|row| (row, of_accounts)));
        }
        // Two databases number their events apart, so time decides. Events from before the times
        // were kept come last, by their numbers, which one database gave.
        rows.sort_by_key(|(row, _)| {
            std::cmp::Reverse((row.get::<Option<i64>, _>("at"), row.get::<i64, _>("seq")))
        });
        rows.truncate(limit as usize);
        rows.iter()
            .map(|(row, of_accounts)| {
                let payload = row.get::<Vec<u8>, _>("payload");
                let detail = if *of_accounts {
                    self.codec.unseal_account(&payload)?
                } else {
                    self.unseal(&payload)?
                };
                Ok(
                    json!({"seq":row.get::<i64,_>("seq"),"kind":row.get::<String,_>("kind"),
                "detail":detail}),
                )
            })
            .collect()
    }
    /// Notes in the app's own history what an administrator did to somebody in a client's accounts.
    /// IDs only: the full entry is in the client's own file.
    pub async fn note_client_person(&self, entry: &Value) -> Result<()> {
        self.event("", "client_person_changed", entry).await
    }
    /// Gives the events of [`Self::access_audit`] their time (`events.at`, Unix milliseconds) in
    /// both databases. A trigger sets it, so no writer has to know the column.
    pub(crate) async fn keep_audit_times(&self) -> Result<()> {
        for (pool, kinds) in [
            (self.accounts_pool, ACCOUNT_EVENTS),
            (self.app_pool, OTHER_EVENTS),
        ] {
            // The web program and the loop start together: one transaction for look and change.
            let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
            let there: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('events') WHERE name='at')",
            )
            .fetch_one(&mut *tx)
            .await?;
            if !there {
                sqlx::query("ALTER TABLE events ADD COLUMN at INTEGER")
                    .execute(&mut *tx)
                    .await?;
            }
            let name = if kinds == ACCOUNT_EVENTS {
                "events_time_accounts"
            } else {
                "events_time_other"
            };
            // One made before a kind was added would leave that kind without a time.
            let same: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master
                WHERE type='trigger' AND name=? AND instr(sql,?)>0)",
            )
            .bind(name)
            .bind(format!("IN ({kinds})"))
            .fetch_one(&mut *tx)
            .await?;
            if same {
                tx.commit().await?;
                continue;
            }
            sqlx::raw_sql(&format!(
                "DROP TRIGGER IF EXISTS {name};
                CREATE TRIGGER {name} AFTER INSERT ON events
                WHEN NEW.session_id='' AND NEW.kind IN ({kinds}) BEGIN
                UPDATE events SET at=CAST((julianday('now')-2440587.5)*86400000 AS INTEGER)
                WHERE seq=NEW.seq; END;"
            ))
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
        }
        Ok(())
    }
    /// Set an account's status and tier with no end date (see [`Self::update_account_tier`]).
    pub async fn update_account_access(
        &self,
        id: &str,
        expected_revision: u64,
        status: AccountStatus,
        tier_id: &str,
    ) -> Result<Value> {
        self.update_account_tier(id, expected_revision, status, tier_id, None)
            .await
    }
    /// Set an account's status and tier, with an optional end date (Unix seconds) after which
    /// it returns to Free. Only a tier ranked above Free and below Administrator may end, and
    /// only in the future. This is the administrator's choice; an active paid grant still
    /// raises the account above it (plus tier 3.8). Writes through the one account writer, so
    /// `auth_epoch` rises; the caller stores the `account_due` row that brings the end, before
    /// calling this.
    pub async fn update_account_tier(
        &self,
        id: &str,
        expected_revision: u64,
        status: AccountStatus,
        tier_id: &str,
        tier_until: Option<u64>,
    ) -> Result<Value> {
        if !access::valid_id(id) || !access::valid_id(tier_id) || expected_revision == 0 {
            bail!("Invalid account update");
        }
        if let Some(until) = tier_until {
            crate::account_ladder::tier_end_allowed(
                &self.read_access_policy()?,
                tier_id,
                until,
                unix_now(),
            )?;
        }
        if id == "admin"
            && (status != AccountStatus::Active || tier_id != access::ADMINISTRATOR_TIER)
        {
            bail!("The original administrator must remain active");
        }
        if self.entitlement_tier(tier_id).await?.is_none() {
            bail!("Entitlement tier not found");
        }
        let (account, _) = self
            .write_tier_sources(id, Some(expected_revision), unix_now(), |sources| {
                sources.status = status;
                sources.admin_tier = tier_id.to_owned();
                sources.admin_until = tier_until;
                Ok(())
            })
            .await?;
        Ok(account)
    }
    /// What [`Self::apply_paid_grant`] would do now, without writing: the caller stores the
    /// `account_due` row for the grant's end between the two.
    pub async fn judge_paid_grant(
        &self,
        id: &str,
        grant: &PaidSource,
        now: u64,
    ) -> Result<PaidResult> {
        let account = self
            .accounts()
            .account_state(id)
            .await?
            .ok_or_else(|| anyhow!("Account not found"))?;
        let mut sources = TierSources::of(&account)?;
        sources.end_by(now);
        judged(&self.read_access_policy()?, &sources, grant, now)
    }
    /// Apply a paid grant (billing service). Only a tier between Free and Administrator, only
    /// for a time to come; never creates an account or touches a role but through the tier. It is
    /// compared with the grant in force: the same one changes nothing.
    pub async fn apply_paid_grant(
        &self,
        id: &str,
        grant: &PaidSource,
        now: u64,
    ) -> Result<PaidAnswer> {
        let policy = self.read_access_policy()?;
        let mut result = PaidResult::Applied;
        let written = self
            .write_tier_sources(id, None, now, |sources| {
                result = judged(&policy, sources, grant, now)?;
                match result {
                    PaidResult::Applied => sources.paid = Some(grant.clone()),
                    PaidResult::Unchanged => {}
                    // Undoes the transaction.
                    _ => bail!("Paid grant refused"),
                }
                Ok(())
            })
            .await;
        PaidAnswer::of(result, written, now)
    }
    /// End the paid grant now if the one in force was applied with `reference`.
    pub async fn end_paid_grant(&self, id: &str, reference: &str, now: u64) -> Result<PaidAnswer> {
        let mut result = PaidResult::Unchanged;
        let written = self
            .write_tier_sources(id, None, now, |sources| {
                // A grant whose end has passed is already gone here, and another one stays.
                let named = |paid: &PaidSource| paid.reference == reference;
                if sources.paid.as_ref().is_some_and(named) {
                    sources.paid = None;
                    result = PaidResult::Applied;
                }
                Ok(())
            })
            .await;
        PaidAnswer::of(result, written, now)
    }
    /// End what has ended by `now`: the administrator's grant (back to Free) and the paid
    /// grant. Returns the new state, or `None` when nothing had ended.
    pub async fn end_passed_grants(
        &self,
        id: &str,
        now: u64,
    ) -> Result<Option<(Value, TierSources)>> {
        let Some(state) = self.accounts().account_state(id).await? else {
            return Ok(None);
        };
        if TierSources::of(&state)?.passed_ends(now).is_empty() {
            return Ok(None);
        }
        self.write_tier_sources(id, None, now, |_| Ok(()))
            .await
            .map(Some)
    }
    /// Set the owner's "catalog models allowed" value (`None`: the tier's default). Never on
    /// an administrator, who is not limited. The access revision stays: only new model calls
    /// read the value, and tools already running or awaiting approval go on.
    pub async fn set_catalog_models(
        &self,
        id: &str,
        allowed: Option<bool>,
    ) -> Result<(Value, TierSources)> {
        self.write_tier_sources(id, None, unix_now(), |sources| {
            if sources.admin_tier == access::ADMINISTRATOR_TIER {
                bail!("Administrators are not limited");
            }
            sources.catalog_models = allowed;
            Ok(())
        })
        .await
    }
    /// The one path that changes an account's tier sources: read them in the writer
    /// transaction, end what has ended by `now`, apply `change`, derive the tier (the higher of the administrator's choice
    /// and an active paid grant) and its role, and write through the account writer (its
    /// `auth_epoch` and access revision rise). Keeps the plain `account_tiers` index (ids,
    /// tier ids and times only) of accounts above Free and the numbered changes for billing in the
    /// same transaction. Each grant that ended is a change of its own with its own end as `since`.
    /// Without an ended grant, an expected revision or a different source nothing is written.
    async fn write_tier_sources(
        &self,
        id: &str,
        expected_revision: Option<u64>,
        now: u64,
        change: impl FnOnce(&mut TierSources) -> Result<()>,
    ) -> Result<(Value, TierSources)> {
        if !access::valid_id(id) {
            bail!("Invalid account update");
        }
        let policy = self.read_access_policy()?;
        let mut tx = self.accounts().begin().await?;
        let account = self
            .accounts()
            .lock_account_in(&mut tx, id)
            .await?
            .ok_or_else(|| anyhow!("Account not found"))?;
        let revision = Principal::from_account(&account)?.access_revision;
        if expected_revision.is_some_and(|expected| expected != revision) {
            bail!("Account revision changed");
        }
        let stored = TierSources::of(&account)?;
        let mut sources = stored.clone();
        let mut changes = Vec::new();
        for end in stored.passed_ends(now) {
            sources.end_by(end);
            changes.push(crate::billing_link::reported(&sources, &policy, end)?.since(end));
        }
        let before = crate::billing_link::reported(&sources, &policy, now)?;
        change(&mut sources)?;
        if expected_revision.is_none() && sources == stored {
            return Ok((account_view(&account)?, stored));
        }
        let after = crate::billing_link::reported(&sources, &policy, now)?;
        if after != before {
            changes.push(after.since(now));
        }
        let tier_id = match &sources.paid {
            Some(paid) if paid.until > now => {
                crate::account_ladder::higher(&policy, &sources.admin_tier, &paid.tier)?
            }
            _ => sources.admin_tier.as_str(),
        }
        .to_owned();
        let role = Role::for_tier(&tier_id);
        // Only visitors who are not signed in hold the anonymous tier, and they hold no other.
        if (account["role"] == "guest") != (role == Role::Guest) {
            bail!("The anonymous tier belongs only to visitors who are not signed in");
        }
        if policy["tiers"].get(&tier_id).is_none() {
            bail!("Entitlement tier not found");
        }
        let status = sources.status;
        let role_value = serde_json::to_value(role)?;
        let granted = (tier_id != sources.admin_tier).then_some(sources.admin_tier.as_str());
        let written = self
            .accounts()
            .apply_access_in(
                &mut tx,
                id,
                webagent_accounts::AccessMutation {
                    expected_revision: revision,
                    status,
                    role: role_value.as_str().ok_or_else(|| anyhow!("Invalid role"))?,
                    tier_id: &tier_id,
                    tier_until: sources.admin_until,
                    sources: Some(webagent_accounts::TierSources {
                        granted_tier: granted,
                        paid: sources
                            .paid
                            .as_ref()
                            .map(|paid| webagent_accounts::PaidGrant {
                                tier: &paid.tier,
                                until: paid.until,
                                reference: &paid.reference,
                            }),
                        catalog_models: sources.catalog_models,
                    }),
                    profile_is_admin: status == AccountStatus::Active
                        && role == Role::Administrator,
                },
            )
            .await?;
        let row = tier_row(&policy, id, &tier_id, &sources)?.map(|row| TierRow {
            since: changes.last().map(|change| change.since),
            ..row
        });
        self.accounts()
            .index_tier_in(&mut tx, id, row.as_ref())
            .await?;
        self.accounts()
            .note_tier_changes_in(&mut tx, id, &changes)
            .await?;
        self.accounts()
            .audit_in(
                &mut tx,
                "account_access_changed",
                &json!({"user_id":id,
            "status":status,"role":role,"tier_id":tier_id,"tier_until":sources.admin_until,
            "granted_tier":granted,"paid_until":sources.paid.as_ref().map(|paid| paid.until),
            "catalog_models":sources.catalog_models,"access_revision":written["access_revision"]}),
            )
            .await?;
        tx.commit().await?;
        Ok((account_view(&written)?, TierSources::of(&written)?))
    }
    /// Accounts above Free from the plain `account_tiers` index (no account record is
    /// decrypted). An account changed before this index existed appears at its next tier change
    /// or [`Self::reconcile_account_tiers`].
    pub async fn accounts_above_free(&self) -> Result<Vec<TierRow>> {
        self.accounts().accounts_above_free().await
    }
    /// Every account above Free as billing hears it at `now()`, by account id, with the newest
    /// change number of the same moment. `now` is asked after the read, so no change is newer
    /// than the time given with the list. A grant that ended and was not noticed yet counts as
    /// ended, at its own end. One row that cannot be judged is an error: billing takes an account
    /// that is missing for Free.
    pub async fn reported_accounts(&self, now: impl FnOnce() -> u64) -> Result<ReportedAccounts> {
        let policy = self.read_access_policy()?;
        let (rows, newest_change) = self.accounts().tier_rows_and_change().await?;
        let as_of = now();
        let mut accounts = Vec::with_capacity(rows.len());
        for row in rows {
            let mut sources = TierSources {
                status: AccountStatus::Active,
                admin_tier: row.admin_tier,
                admin_until: row.grant_until,
                paid: match (row.paid_tier, row.paid_until) {
                    (Some(tier), Some(until)) => Some(PaidSource {
                        tier,
                        until,
                        reference: String::new(),
                    }),
                    _ => None,
                },
                catalog_models: None,
            };
            let ended = sources.passed_ends(as_of).pop();
            sources.end_by(as_of);
            let reported = crate::billing_link::reported(&sources, &policy, as_of)?;
            if reported.tier != access::FREE_TIER {
                accounts.push((row.user_id, reported, ended.or(row.since)));
            }
        }
        Ok(ReportedAccounts {
            as_of,
            newest_change,
            accounts,
        })
    }
    /// Brings the plain `account_tiers` index in line with the account records, which it can
    /// differ from: records written before it existed, administrators made at installation and
    /// test accounts are not in it. Must have succeeded before billing is sent the list of
    /// accounts, because an account missing there counts as Free: one record that cannot be read
    /// is therefore an error and changes nothing. A corrected row's time of change is unknown.
    /// Notes no change, since the whole list follows.
    pub async fn reconcile_account_tiers(&self) -> Result<()> {
        let policy = self.read_access_policy()?;
        let mut tx = self.accounts().begin_immediate().await?;
        let mut stored: std::collections::BTreeMap<String, TierRow> = self
            .accounts()
            .tier_rows_in(&mut tx)
            .await?
            .into_iter()
            .map(|row| (row.user_id.clone(), row))
            .collect();
        for (id, account) in self.accounts().all_account_states_in(&mut tx).await? {
            let principal = Principal::from_account(&account)?;
            if principal.user_id != id {
                bail!("Account identity conflict");
            }
            let row = tier_row(
                &policy,
                &id,
                &principal.tier_id,
                &TierSources::of(&account)?,
            )?;
            let known = stored.remove(&id).map(|row| TierRow { since: None, ..row });
            if row == known {
                continue;
            }
            // Removed first, so that the wrong row's time of change does not stay.
            self.accounts().index_tier_in(&mut tx, &id, None).await?;
            if row.is_some() {
                self.accounts()
                    .index_tier_in(&mut tx, &id, row.as_ref())
                    .await?;
            }
        }
        for id in stored.into_keys() {
            self.accounts().index_tier_in(&mut tx, &id, None).await?;
        }
        tx.commit().await
    }
    pub async fn entitlement_tier(&self, id: &str) -> Result<Option<Tier>> {
        if !access::valid_id(id) {
            bail!("Invalid tier ID");
        }
        let policy = self.read_access_policy()?;
        if policy["tiers"].get(id).is_none() {
            return Ok(None);
        }
        Ok(Some(crate::account_ladder::effective(&policy, id)?))
    }
    pub async fn entitlement_tiers(&self) -> Result<Vec<Tier>> {
        let policy = self.read_access_policy()?;
        let tiers = policy["tiers"]
            .as_object()
            .ok_or_else(|| anyhow!("Policy tiers missing"))?;
        tiers
            .values()
            .map(|value| {
                let tier: Tier = serde_json::from_value(value.clone())?;
                tier.validate()?;
                Ok(tier)
            })
            .collect()
    }
    /// Afterwards, without the gate: [`Self::tier_clients`] for the people of client groups.
    pub async fn save_entitlement_tier(
        &self,
        mut tier: Tier,
        expected_revision: u64,
    ) -> Result<Tier> {
        tier.revision = expected_revision
            .checked_add(1)
            .ok_or_else(|| anyhow!("Tier revision overflow"))?;
        tier.validate()?;
        // Before the file is written: below, every account must be readable, or the new limits
        // would be live with no grant invalidated and nothing recorded.
        let unreadable = self.accounts().unreadable_accounts().await?;
        if !unreadable.is_empty() {
            bail!("{UNREADABLE_ACCOUNTS}{}", unreadable.join(", "));
        }
        {
            let _lock = self.policy_lock()?;
            let mut policy = self.read_access_policy()?;
            if policy["tiers"][&tier.id]["revision"].as_u64().unwrap_or(0) != expected_revision {
                bail!("Tier revision changed");
            }
            let mut order = crate::account_ladder::order(&policy)?;
            if !order.contains(&tier.id) {
                let position = order
                    .iter()
                    .position(|id| id == crate::FREE_TIER)
                    .or_else(|| order.iter().position(|id| id == "anonymous"))
                    .unwrap_or(order.len());
                order.insert(position, tier.id.clone());
            }
            policy["tiers"][&tier.id] = serde_json::to_value(&tier)?;
            policy["tier_order"] = json!(order);
            policy["revision"] = json!(policy["revision"]
                .as_u64()
                .unwrap_or(0)
                .checked_add(1)
                .ok_or_else(|| anyhow!("Policy revision overflow"))?);
            self.write_level_policy(&policy, &tier.id)?;
        }
        // File authority is published first; runtime tier revisions invalidate old grants.
        // Immediate: it reads before it writes (see `migrate_access_v1`).
        let mut tx = self.accounts().begin_immediate().await?;
        for (id, account) in self.accounts().all_account_states_in(&mut tx).await? {
            if account["tier_id"] != tier.id {
                continue;
            }
            let revision = Principal::from_account(&account)?.access_revision;
            self.accounts()
                .bump_access_version_in(&mut tx, &id, revision)
                .await?;
        }
        self.accounts()
            .audit_in(
                &mut tx,
                "tier_changed",
                &json!({"tier_id":tier.id,"revision":tier.revision}),
            )
            .await?;
        tx.commit().await?;
        Ok(tier)
    }
    pub async fn agent_membership(&self, user: &str, agent: &str) -> Result<Option<Value>> {
        if !access::valid_id(user) {
            bail!("Invalid membership identity");
        }
        self.for_agent(agent).await?;
        let row: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT value FROM agent_memberships WHERE user_id=? AND agent_id=?",
        )
        .bind(user)
        .bind(agent)
        .fetch_optional(self.agent_pool)
        .await?;
        row.map(|blob| self.unseal_agent(&blob)).transpose()
    }
    pub async fn agent_owner(&self, agent: &str) -> Result<String> {
        self.for_agent(agent).await?;
        let owner = self.directory_owner(agent).await?;
        let (blob, accounts): (Vec<u8>, String) =
            sqlx::query_as("SELECT metadata,accounts_id FROM agents WHERE id=?")
                .bind(agent)
                .fetch_one(self.agent_pool)
                .await?;
        AccountsId::parse(&accounts)?;
        owner_agrees(agent, &owner, &self.unseal_agent(&blob)?)?;
        Ok(owner)
    }
    /// The owner the directory names ([`Self::directory_owner`]) and the group of `user` by the
    /// index, in one statement.
    pub(crate) async fn owner_and_group(
        &self,
        user: &str,
        agent: &str,
    ) -> Result<(String, AccountsId)> {
        let (owner, indexed): (String, Option<String>) = sqlx::query_as(
            "SELECT owner_id,(SELECT accounts_id FROM account_index WHERE user_id=?)
            FROM agent_directory WHERE id=?",
        )
        .bind(user)
        .bind(agent)
        .fetch_one(self.app_pool)
        .await?;
        #[cfg(test)]
        crate::authority::between_reads::after(crate::authority::between_reads::Read::Application)
            .await;
        Ok((owner, Self::group_named(user, indexed.as_deref())?))
    }
    /// The owner the directory names. The agent's own record must name the same one
    /// ([`Self::agent_and_membership`], [`Self::agent_owner`]) before anything rests on it.
    pub(crate) async fn directory_owner(&self, agent: &str) -> Result<String> {
        let owner = sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
            .bind(agent)
            .fetch_one(self.app_pool)
            .await?;
        #[cfg(test)]
        crate::authority::between_reads::after(crate::authority::between_reads::Read::Application)
            .await;
        Ok(owner)
    }
    /// The agent's metadata, `user`'s stored membership and whose accounts the agent uses, read in
    /// one statement; refused when the agent's record does not name `owner`.
    pub(crate) async fn agent_and_membership(
        &self,
        user: &str,
        agent: &str,
        owner: &str,
    ) -> Result<(Value, Option<Value>, AccountsId)> {
        if !access::valid_id(user) {
            bail!("Invalid membership identity");
        }
        self.for_agent(agent).await?;
        let (metadata, membership, accounts): (Vec<u8>, Option<Vec<u8>>, String) = sqlx::query_as(
            "SELECT metadata,
                (SELECT value FROM agent_memberships WHERE user_id=?1 AND agent_id=?2),
                accounts_id
            FROM agents WHERE id=?2",
        )
        .bind(user)
        .bind(agent)
        .fetch_one(self.agent_pool)
        .await?;
        let accounts = AccountsId::parse(&accounts)?;
        let metadata = self.unseal_agent(&metadata)?;
        owner_agrees(agent, owner, &metadata)?;
        let membership = membership
            .map(|membership| self.unseal_agent(&membership))
            .transpose()?;
        Ok((metadata, membership, accounts))
    }
    pub async fn agent_authority(&self, user: &str, agent: &str) -> Result<Value> {
        if !access::valid_id(user) {
            bail!("Invalid membership identity");
        }
        self.for_agent(agent).await?;
        let (owner, group) = self.owner_and_group(user, agent).await?;
        let from = self.caller_accounts(group.clone()).await?;
        // The accounts before and after the agent's records, as `live_access` reads them, so the
        // answer was true at one moment.
        let mut looks = crate::account_looks::Looks::default();
        let (stored, membership, accounts) = loop {
            let stored = self.look(&from, user, Some(&owner), &mut looks).await?;
            let (_, membership, accounts) = self.agent_and_membership(user, agent, &owner).await?;
            if self
                .unchanged(&from, &stored, user, Some(&owner), &mut looks)
                .await?
            {
                break (stored, membership, accounts);
            }
        };
        let account = self
            .caller_state(&from, &stored, user)?
            .ok_or_else(|| anyhow!("Account not found"))?;
        let principal = Principal::from_account(&account)?;
        if membership.as_ref().is_some_and(|v| {
            v["user_id"] != user
                || v["agent_id"] != agent
                || v["revision"].as_u64().is_none_or(|r| r == 0)
        }) {
            bail!("Invalid membership record");
        }
        let relationship: Relationship = membership
            .as_ref()
            .map(|v| serde_json::from_value(v["relationship"].clone()))
            .transpose()?
            .unwrap_or(Relationship::Revoked);
        let operator = owner == user
            || membership
                .as_ref()
                .is_some_and(|v| v["agent_administrator"] == true && v["relationship"] == "member");
        // #432: a restricted or missing owner takes the agent from everybody else, appointed
        // agent administrators included (asked only for a caller who is not the owner; the
        // owner's own status already decides through `principal`).
        let blocked = (owner != user
            && self.stored_owner_block(stored.owner.as_deref())?.is_some())
            || !crate::membership::group_admits(
                &accounts,
                &group,
                owner == user,
                &principal,
                membership.as_ref(),
            )?;
        Ok(
            json!({"agent_id":agent,"owner_id":owner,"relationship":relationship,
            "revision":membership.as_ref().and_then(|v|v["revision"].as_u64()).unwrap_or(0),
            "agent_operator":operator,"agent_administrator":operator,
            "installation_administrator":principal.administrator(),
            "blocked":blocked,
            "can_manage":principal.active() && operator && !blocked,
            "can_use":principal.active() && relationship!=Relationship::Revoked && !blocked}),
        )
    }
    pub async fn agent_memberships(&self, agent: &str) -> Result<Vec<Value>> {
        self.for_agent(agent).await?;
        let rows =
            sqlx::query("SELECT value FROM agent_memberships WHERE agent_id=? ORDER BY user_id")
                .bind(agent)
                .fetch_all(self.agent_pool)
                .await?;
        let mut members = Vec::new();
        for row in &rows {
            let mut value = self.unseal_agent(&row.get::<Vec<u8>, _>("value"))?;
            // A user who removed the agent is no longer one of its members.
            if value["origin"] == "left" {
                continue;
            }
            value["agent_operator"] =
                json!(value["agent_administrator"] == true || value["relationship"] == "owner");
            value["capability_level_id"] = json!(crate::capabilities::membership_level(
                Some(&value),
                serde_json::from_value(value["relationship"].clone())?
            )?);
            members.push(value);
        }
        Ok(members)
    }
    pub async fn assign_agent_membership(
        &self,
        actor: &str,
        user: &str,
        agent: &str,
        relationship: Relationship,
        operator: bool,
        expected: u64,
    ) -> Result<Value> {
        validate_membership_actor(actor)?;
        self.write_agent_membership(
            user,
            agent,
            relationship,
            expected,
            Some((actor, operator)),
            None,
            "explicit",
        )
        .await
    }
    pub async fn set_agent_membership(
        &self,
        user: &str,
        agent: &str,
        relationship: Relationship,
        expected: u64,
    ) -> Result<Value> {
        self.write_agent_membership(user, agent, relationship, expected, None, None, "explicit")
            .await
    }
    /// A non-owner removes the agent from their own list: access is revoked and the
    /// hidden row keeps app-login or visitor access from granting it again.
    pub async fn leave_agent(&self, user: &str, agent: &str) -> Result<Value> {
        let current = self
            .agent_membership(user, agent)
            .await?
            .filter(|v| v["origin"] != "left");
        let expected = current.and_then(|v| v["revision"].as_u64()).unwrap_or(0);
        self.write_agent_membership(
            user,
            agent,
            Relationship::Revoked,
            expected,
            None,
            None,
            "left",
        )
        .await
    }
    /// Removes a removed account's membership of `agent` (an expired guest's), raising the
    /// agent's revision and keeping an audit receipt like every membership write. Returns
    /// whether a row went.
    pub async fn remove_agent_membership(&self, user: &str, agent: &str) -> Result<bool> {
        self.remove_row(user, agent, None, "guest_expired").await
    }
    /// Removes what the website chat wrote when it let `user` in as a guest of `agent`, now that
    /// they have an account, so that the agent's rules decide as for anybody with one. What
    /// somebody decided about them stays. Returns whether a row went.
    pub async fn forget_guest_entry(&self, user: &str, agent: &str) -> Result<bool> {
        let row: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT value FROM agent_memberships WHERE user_id=? AND agent_id=?",
        )
        .bind(user)
        .bind(agent)
        .fetch_optional(self.agent_pool)
        .await?;
        let Some(row) = row else {
            return Ok(false);
        };
        if !crate::membership::is_guest_entry(&self.unseal_agent(&row)?) {
            return Ok(false);
        }
        self.remove_row(user, agent, Some(&row), "guest_signed_in")
            .await
    }
    /// Removes the membership; with `only`, just while it is still exactly that.
    async fn remove_row(
        &self,
        user: &str,
        agent: &str,
        only: Option<&[u8]>,
        reason: &str,
    ) -> Result<bool> {
        let mut tx = self.agent_pool.begin().await?;
        let removed = sqlx::query(
            "DELETE FROM agent_memberships WHERE user_id=?1 AND agent_id=?2 \
             AND (?3 IS NULL OR value=?3)",
        )
        .bind(user)
        .bind(agent)
        .bind(only)
        .execute(&mut *tx)
        .await?
        .rows_affected()
            > 0;
        if removed {
            sqlx::query("UPDATE agents SET revision=revision+1 WHERE id=?")
                .bind(agent)
                .execute(&mut *tx)
                .await?;
            let receipt = json!({"agent_id":agent,"user_id":user,"removed":true,
                "reason":reason});
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                .bind(format!(
                    "agent:{agent}:membership_audit:{}",
                    uuid::Uuid::new_v4()
                ))
                .bind(self.seal_agent(&receipt)?)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(removed)
    }
    pub async fn manage_agent_member(
        &self,
        actor: &str,
        user: &str,
        agent: &str,
        level: Option<&str>,
        blocked: bool,
        expected: u64,
    ) -> Result<Value> {
        if blocked && level.is_some() {
            bail!("Blocked membership cannot have a level");
        }
        let operator = level == Some("operator");
        self.write_agent_membership(
            user,
            agent,
            if blocked {
                Relationship::Revoked
            } else if level.is_some_and(|v| v != "visitor") {
                Relationship::Member
            } else {
                Relationship::Caller
            },
            expected,
            Some((actor, operator)),
            level,
            if blocked {
                "blocked"
            } else if level.is_none() {
                "removed"
            } else {
                "explicit"
            },
        )
        .await
    }
    /// Refuses to give the person `target` of `group` access to an agent that uses other accounts.
    /// `tx` holds the agent's write lock, so the agent keeps its accounts until the write.
    pub(crate) async fn check_may_be_given(
        &self,
        tx: &mut sqlx::SqliteConnection,
        agent: &str,
        group: &AccountsId,
        target: &Value,
        operator: bool,
    ) -> Result<()> {
        let accounts: String = sqlx::query_scalar("SELECT accounts_id FROM agents WHERE id=?")
            .bind(agent)
            .fetch_one(tx)
            .await?;
        let role = Principal::from_account(target)?.role;
        if !crate::membership::may_be_given(&AccountsId::parse(&accounts)?, group, role, operator) {
            bail!("This agent uses other accounts");
        }
        Ok(())
    }
    async fn write_agent_membership(
        &self,
        user: &str,
        agent: &str,
        relationship: Relationship,
        expected: u64,
        actor: Option<(&str, bool)>,
        level: Option<&str>,
        origin: &str,
    ) -> Result<Value> {
        validate_membership_update(user, agent, relationship)?;
        let owner = self.agent_owner(agent).await?;
        if (owner == user && relationship != Relationship::Owner)
            || (owner != user && relationship == Relationship::Owner)
        {
            bail!("Agent owner relationship cannot be changed");
        }
        let (group, target) = self.account_in_its_group(user).await?;
        let target = target.ok_or_else(|| anyhow!("Account not found"))?;
        if actor.is_some_and(|(_, operator)| operator) && target["role"] == "guest" {
            bail!("Anonymous identities cannot be Operators");
        }
        let mut tx = self.agent_pool.begin().await?;
        sqlx::query("UPDATE agents SET revision=revision WHERE id=?")
            .bind(agent)
            .execute(&mut *tx)
            .await?;
        let blob: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT value FROM agent_memberships WHERE user_id=? AND agent_id=?",
        )
        .bind(user)
        .bind(agent)
        .fetch_optional(&mut *tx)
        .await?;
        if relationship != Relationship::Revoked && origin == "explicit" {
            self.check_may_be_given(
                &mut tx,
                agent,
                &group,
                &target,
                relationship == Relationship::Owner || actor.is_some_and(|(_, operator)| operator),
            )
            .await?;
        }
        // A user who left is listed nowhere, so re-adding them starts a new membership.
        let previous = blob
            .as_ref()
            .map(|b| self.unseal_agent(b))
            .transpose()?
            .filter(|v| v["origin"] != "left");
        if previous
            .as_ref()
            .and_then(|v| v["revision"].as_u64())
            .unwrap_or(0)
            != expected
        {
            bail!("Membership revision changed");
        }
        if let Some(level) = level {
            let bytes: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
                .bind(agent)
                .fetch_one(&mut *tx)
                .await?;
            if !crate::capabilities::CapabilityLevels::from_metadata(&self.unseal_agent(&bytes)?)?
                .levels
                .contains_key(level)
            {
                bail!("Capability level not found");
            }
        }
        let operator = if let Some((actor, operator)) = actor {
            let account = self
                .account_by_id(actor)
                .await?
                .ok_or_else(|| anyhow!("Actor not found"))?;
            let member: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT value FROM agent_memberships WHERE user_id=? AND agent_id=?",
            )
            .bind(actor)
            .bind(agent)
            .fetch_optional(&mut *tx)
            .await?;
            let delegated = member
                .as_ref()
                .map(|b| self.unseal_agent(b))
                .transpose()?
                .is_some_and(|v| v["relationship"] == "member" && v["agent_administrator"] == true);
            if !Principal::from_account(&account)?.active() || !(actor == owner || delegated) {
                bail!("Agent Operator required");
            }
            if user == owner {
                bail!("Owner appointment is protected");
            }
            // Only the owner appoints, demotes or removes operators; operators manage the rest.
            let was_operator = previous
                .as_ref()
                .is_some_and(|v| v["agent_administrator"] == true);
            if (operator || was_operator) && actor != owner {
                bail!("Only the agent owner can appoint or remove Operators");
            }
            if operator && relationship != Relationship::Member {
                bail!("Operator must be a member");
            }
            operator
        } else {
            previous
                .as_ref()
                .is_some_and(|v| v["agent_administrator"] == true)
                && relationship == Relationship::Member
        };
        // A test account manages only agents it owns itself (which are test agents).
        if operator && user != owner && webagent_accounts::is_test_account(&target) {
            bail!("A test account cannot manage another account's agent");
        }
        let revision = expected
            .checked_add(1)
            .ok_or_else(|| anyhow!("Membership revision overflow"))?;
        let mut value = json!({"user_id":user,"agent_id":agent,"relationship":relationship,
            "agent_administrator":operator,"revision":revision,"origin":origin});
        if actor.is_some() {
            value["by_operator"] = json!(true);
        }
        value["capability_level_id"] = if operator || relationship == Relationship::Owner {
            json!("operator")
        } else if let Some(level) = level {
            json!(level)
        } else {
            previous
                .as_ref()
                .and_then(|v| v.get("capability_level_id"))
                .filter(|v| *v != "operator" && *v != "administrator")
                .cloned()
                .unwrap_or_else(|| {
                    json!(if relationship == Relationship::Member {
                        "member"
                    } else {
                        "visitor"
                    })
                })
        };
        sqlx::query("INSERT INTO agent_memberships(user_id,agent_id,value) VALUES(?,?,?) ON CONFLICT(user_id,agent_id) DO UPDATE SET value=excluded.value")
            .bind(user).bind(agent).bind(self.seal_agent(&value)?).execute(&mut *tx).await?;
        sqlx::query("UPDATE agents SET revision=revision+1 WHERE id=?")
            .bind(agent)
            .execute(&mut *tx)
            .await?;
        let receipt = json!({"agent_id":agent,"user_id":user,"actor_id":actor.map(|v|v.0),"revision":revision,"relationship":relationship,"operator":operator});
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(format!(
                "agent:{agent}:membership_audit:{}",
                uuid::Uuid::new_v4()
            ))
            .bind(self.seal_agent(&receipt)?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if actor.is_some() {
            self.list_membership_change(&receipt).await;
        }
        Ok(value)
    }
    /// Puts a person's change of a member into the list [`Self::access_audit`] gives (#878). The
    /// record that commits with the change stays in the agent's own database; this entry is beside
    /// it, in the application's, so a failure is only reported: the change has been made.
    pub(crate) async fn list_membership_change(&self, change: &Value) {
        if let Err(error) = self.event("", "agent_membership_changed", change).await {
            tracing::warn!(%error, "A member change is missing from the access history");
        }
    }
}

pub fn validate_membership_update(
    user_id: &str,
    agent_id: &str,
    relationship: Relationship,
) -> Result<()> {
    if !access::valid_id(user_id) || !access::valid_agent_id(agent_id) {
        bail!("Invalid membership identity");
    }
    if user_id == "admin" && agent_id == "shared_default" && relationship != Relationship::Owner {
        bail!("The original administrator must retain its agent");
    }
    Ok(())
}
pub fn validate_membership_actor(actor_id: &str) -> Result<()> {
    if !crate::valid_id(actor_id) {
        bail!("Invalid actor identity");
    }
    Ok(())
}

impl<C: RecordCodec> Repository<'_, C> {
    pub async fn migrate_access_v1(&self) -> Result<()> {
        let marker: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT value FROM docs WHERE key='storage:access_v1'")
                .fetch_optional(self.app_pool)
                .await?;
        if let Some(marker) = &marker {
            if self.unseal(marker)?["version"] != 1 {
                bail!("Unsupported access migration marker");
            }
        }
        // The account first, then what app.db keeps about it. Both run at every start, so a crash
        // between them, or between an administrator and the membership, is repaired by the next.
        let administrator = self
            .accounts()
            .initialize_admin_assignment(
                AccountStatus::Active,
                "administrator",
                access::ADMINISTRATOR_TIER,
            )
            .await?;
        // Immediate: SQLite does not wait for another writer when a transaction that has read
        // starts to write; it fails at once with "database is locked" (#743).
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        if administrator {
            self.keep_admin_membership_in(&mut tx).await?;
        }
        sqlx::query("INSERT OR IGNORE INTO docs(key,value) VALUES('storage:access_v1',?)")
            .bind(self.seal(&json!({"version":1}))?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
    /// One-time move to the administrator/free/anonymous tiers: renames the former
    /// `operator` and `basic` tier IDs, puts guests on anonymous and derives every role
    /// from its tier. Idempotent; an account already consistent is left untouched, and so is one
    /// whose record cannot be read: it stays closed and the start goes on.
    pub async fn migrate_tiers_v2(&self) -> Result<()> {
        // Immediate: it reads before it writes (see `migrate_access_v1`).
        let mut tx = self.accounts().begin_immediate().await?;
        let (readable, unreadable) = self.accounts().readable_account_states_in(&mut tx).await?;
        if !unreadable.is_empty() {
            tracing::error!(
                accounts = %unreadable.join(", "),
                "Account records that cannot be read: these accounts stay closed"
            );
        }
        for (id, account) in readable {
            let Some(tier) = account["tier_id"].as_str() else {
                continue;
            };
            let tier = if account["role"] == "guest" {
                access::ANONYMOUS_TIER
            } else {
                match tier {
                    "operator" => access::ADMINISTRATOR_TIER,
                    "basic" => access::FREE_TIER,
                    other => other,
                }
            };
            let role = serde_json::to_value(Role::for_tier(tier))?;
            if account["tier_id"] == tier && account["role"] == role {
                continue;
            }
            let status = webagent_accounts::account_status(&account)?;
            let revision = account["access_revision"].as_u64().unwrap_or(1);
            self.accounts()
                .apply_access_in(
                    &mut tx,
                    &id,
                    webagent_accounts::AccessMutation {
                        expected_revision: revision,
                        status,
                        role: role.as_str().unwrap_or("user"),
                        tier_id: tier,
                        tier_until: account["tier_until"].as_u64(),
                        sources: None,
                        profile_is_admin: status == AccountStatus::Active
                            && tier == access::ADMINISTRATOR_TIER,
                    },
                )
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

impl<C: RecordCodec> Repository<'_, C> {
    pub async fn initialize_authorization_tables(&self) -> Result<()> {
        // Tiers live in the access policy file; the former seed table is gone.
        sqlx::raw_sql("DROP TABLE IF EXISTS entitlement_tiers;
   CREATE TABLE IF NOT EXISTS agent_memberships(user_id TEXT NOT NULL,agent_id TEXT NOT NULL,value BLOB NOT NULL,PRIMARY KEY(user_id,agent_id));")
   .execute(self.app_pool).await?;
        self.release_memberships_from_accounts().await?;
        self.keep_audit_times().await?;
        crate::billing_link::schema(self.app_pool, self.accounts_pool).await
    }
    /// Earlier releases tied the legacy memberships to the account table beside them, which a
    /// table in another database cannot be. SQLite drops a reference only with its table, so the
    /// rows go through a new one, all in one transaction.
    async fn release_memberships_from_accounts(&self) -> Result<()> {
        const REFERENCES: &str =
            "SELECT COUNT(*) FROM pragma_foreign_key_list('agent_memberships')";
        let references: i64 = sqlx::query_scalar(REFERENCES)
            .fetch_one(self.app_pool)
            .await?;
        if references == 0 {
            return Ok(());
        }
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        // The web program and the loop start together: the other one may have done it.
        let references: i64 = sqlx::query_scalar(REFERENCES).fetch_one(&mut *tx).await?;
        if references > 0 {
            sqlx::raw_sql("CREATE TABLE agent_memberships_free(user_id TEXT NOT NULL,agent_id TEXT NOT NULL,value BLOB NOT NULL,PRIMARY KEY(user_id,agent_id));
   INSERT INTO agent_memberships_free(user_id,agent_id,value) SELECT user_id,agent_id,value FROM agent_memberships;
   DROP TABLE agent_memberships;
   ALTER TABLE agent_memberships_free RENAME TO agent_memberships;")
   .execute(&mut *tx).await?;
        }
        Ok(tx.commit().await?)
    }
    /// The first administrator's legacy membership; one that is there stays as it is.
    async fn keep_admin_membership_in(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    ) -> Result<()> {
        let membership = json!({"user_id":"admin","agent_id":"shared_default","relationship":Relationship::Owner,"revision":1});
        sqlx::query(
            "INSERT OR IGNORE INTO agent_memberships(user_id,agent_id,value) VALUES(?,?,?)",
        )
        .bind("admin")
        .bind("shared_default")
        .bind(self.seal(&membership)?)
        .execute(&mut **tx)
        .await?;
        Ok(())
    }
}
