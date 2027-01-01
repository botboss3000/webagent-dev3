//! In-app model health notices and model-problem push jobs: keeps the shared notice entries in
//! line with the health records and current model lists, and saves one per-user notice entry per
//! outage. Audiences: the connection owner for an own model, all administrators for a catalog
//! model, and while an agent has no healthy model left, also the agent owner and active
//! operators.
use crate::store::StoreExt;
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use webagent_access::Principal;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_accounts_host::AccountsStore;
use webagent_models::health::{
    agent_has_no_healthy_model, close_reason, target_name, HealthNoticeRow, HealthRecord,
    NoticeCatalog,
};
use webagent_notifications::push::model as push_model;
use webagent_notifications_host_storage::UserNotices;

/// Delivered recovered or closed notice rows are deleted after this long.
const NOTICE_RETENTION_SECONDS: u64 = 7 * 24 * 3600;
/// Most agents a notice names.
const NAMED_AGENTS: usize = 10;

impl crate::Store {
    /// Bring the shared model health notice entries, the per-user notices and the model-problem
    /// push jobs in line with the current health records. Called by the probe worker after its
    /// probes; safe to call again at any time.
    pub async fn sync_model_notices(&self, at: u64) -> Result<()> {
        let repo = self.models_repository();
        let records = repo.all_model_health().await?;
        let rows = repo.model_health_notices().await?;
        let has_inactive = records.values().any(|record| !record.active);
        let needs_catalog = has_inactive
            || rows.iter().any(|row| {
                row.state == "inactive" || row.user_state.as_deref() != Some(row.state.as_str())
            });
        if !needs_catalog && rows.is_empty() {
            return Ok(());
        }
        let catalog = if needs_catalog {
            repo.notice_catalog().await?
        } else {
            NoticeCatalog::default()
        };

        // 1. Reconcile open entries with the health records and current model lists.
        for row in rows.iter().filter(|row| row.state == "inactive") {
            let next = open_entry_next(&row.target, row.outage, records.get(&row.target), &catalog);
            if let Some((state, reason)) = next {
                repo.set_model_health_notice(
                    &row.target,
                    row.outage,
                    &row.user_id,
                    state,
                    reason,
                    at,
                )
                .await?;
            }
        }

        // 2. Add entries for the audiences of currently open outages. Reading every account is
        // needed only when there is an outage to notify.
        let active_outages: Vec<(String, u64, Option<&'static str>)> = records
            .values()
            .filter(|record| !record.active && catalog.targets.contains_key(&record.target))
            .map(|record| {
                (
                    record.target.clone(),
                    record.outage_since,
                    record
                        .reason
                        .map(webagent_models::health::HealthReason::as_str),
                )
            })
            .collect();
        if !active_outages.is_empty() {
            let accounts = self.accounts_by_id().await?;
            for (target, outage, reason) in active_outages {
                let Some(info) = catalog.targets.get(&target) else {
                    continue;
                };
                let mut audience: BTreeMap<String, &'static str> = BTreeMap::new();
                if info.platform {
                    for (user_id, account) in &accounts {
                        if Principal::from_account(account).is_ok_and(|p| p.administrator()) {
                            audience.insert(user_id.clone(), "administrator");
                        }
                    }
                } else if let Some(owner) = &info.owner {
                    if accounts.contains_key(owner) {
                        audience.insert(owner.clone(), "owner");
                    }
                }
                for agent in &info.agents {
                    if !agent_has_no_healthy_model(agent, &records, &catalog) {
                        continue;
                    }
                    if let Some(owner) = agent_owner(&self.app_pool, agent).await? {
                        if accounts.contains_key(&owner) {
                            audience.entry(owner).or_insert("agent");
                        }
                    }
                    for member in self.agent_memberships(agent).await? {
                        if member["agent_operator"] != true {
                            continue;
                        }
                        let Some(user_id) = member["user_id"].as_str() else {
                            continue;
                        };
                        let active = accounts
                            .get(user_id)
                            .and_then(|account| Principal::from_account(account).ok())
                            .is_some_and(|principal| principal.active());
                        if active {
                            audience.entry(user_id.to_owned()).or_insert("agent");
                        }
                    }
                }
                let outage_i64 = i64::try_from(outage).unwrap_or(i64::MAX);
                for (user_id, role) in audience {
                    let reference = format!("model_health:{outage}:{target}");
                    let inserted = repo
                        .open_model_health_notice(
                            &target, outage, &user_id, role, &reference, reason, at,
                        )
                        .await?;
                    if !inserted {
                        continue;
                    }
                    let at_i64 = i64::try_from(at).unwrap_or(i64::MAX);
                    if let Err(error) = push_model::enqueue_problem(
                        &self.app_pool,
                        &target,
                        outage_i64,
                        &user_id,
                        at_i64,
                    )
                    .await
                    {
                        tracing::warn!(%error, "Model problem push could not be queued");
                    }
                }
            }
        }

        // 3. Save each entry whose current state has not been delivered to its user yet.
        let rows = repo.model_health_notices().await?;
        for row in rows {
            if row.user_state.as_deref() == Some(row.state.as_str()) {
                continue;
            }
            let Some((kind, severity, message, action, read)) = notice_text(&row, &catalog) else {
                continue;
            };
            let (agents, more) = self.affected_agents(&row, &catalog).await;
            let extra = json!({
                "target": row.target,
                "state": row.state,
                "reason": row.reason,
                "action": action,
                "agents": agents,
                "agents_more": more,
            });
            let delivered = match self.for_user(&row.user_id).await {
                Ok(store) => {
                    store
                        .save_notice(&row.reference, kind, severity, &message, &extra, read)
                        .await
                }
                Err(error) => Err(error),
            };
            match delivered {
                Ok(()) => {
                    repo.mark_model_health_notice_user(
                        &row.target,
                        row.outage,
                        &row.user_id,
                        &row.state,
                        at,
                    )
                    .await?;
                }
                Err(error) => {
                    tracing::warn!(user = %row.user_id, %error, "Model health notice could not be saved");
                }
            }
        }

        // 4. Delete rows of accounts that no longer exist and old delivered entries.
        let rows = repo.model_health_notices().await?;
        let users: std::collections::BTreeSet<String> =
            rows.iter().map(|row| row.user_id.clone()).collect();
        for user in users {
            if !self.account_exists(&user).await? {
                repo.delete_model_health_notices_for_user(&user).await?;
            }
        }
        repo.prune_model_health_notices(at.saturating_sub(NOTICE_RETENTION_SECONDS))
            .await?;
        Ok(())
    }

    /// The agents that use the model of `row`, as its reader may see them: those they own or are an
    /// Operator of by name, at most [`NAMED_AGENTS`], and how many others.
    async fn affected_agents(
        &self,
        row: &HealthNoticeRow,
        catalog: &NoticeCatalog,
    ) -> (Vec<Value>, usize) {
        let Some(info) = catalog.targets.get(&row.target) else {
            return (Vec::new(), 0);
        };
        let mut named = Vec::new();
        for agent in &info.agents {
            if named.len() == NAMED_AGENTS {
                break;
            }
            // An agent that cannot be read is only counted: it must not hold up the notice.
            if let Ok(Some(name)) = self.name_for(agent, &row.user_id).await {
                named.push(json!({"id": agent, "name": name}));
            }
        }
        let more = info.agents.len() - named.len();
        (named, more)
    }

    /// The name of `agent` for its owner or an Operator, `None` for anybody else.
    async fn name_for(&self, agent: &str, user: &str) -> Result<Option<String>> {
        let owns = agent_owner(&self.app_pool, agent).await?.as_deref() == Some(user);
        let theirs = owns
            || self.agent_memberships(agent).await?.iter().any(|member| {
                member["agent_operator"] == true && member["user_id"].as_str() == Some(user)
            });
        if !theirs {
            return Ok(None);
        }
        let view = self.for_agent(agent).await?;
        Ok(sqlx::query_scalar("SELECT name FROM agents WHERE id=?")
            .bind(agent)
            .fetch_optional(&view.agent_pool)
            .await?)
    }

    /// Every account that can be read: nobody else misses a notice because of a damaged record.
    async fn accounts_by_id(&self) -> Result<BTreeMap<String, Value>> {
        let mut accounts = BTreeMap::new();
        for user_id in self.all_user_ids().await? {
            if let Some(account) = self.listed_account(&user_id).await?.whole() {
                accounts.insert(user_id, account);
            }
        }
        Ok(accounts)
    }
}

/// The next state of an open entry, or `None` to leave it open. An absent target is closed
/// only after a complete catalog pass; an unreadable catalog leaves it open for the next tick.
fn open_entry_next(
    target: &str,
    outage: u64,
    record: Option<&HealthRecord>,
    catalog: &NoticeCatalog,
) -> Option<(&'static str, Option<&'static str>)> {
    match record {
        Some(record) if record.active => Some(("recovered", None)),
        Some(record) if record.outage_since != outage => Some(("closed", Some("replaced"))),
        Some(_) if catalog.targets.contains_key(target) => None,
        Some(_) if held_open(target, catalog) => None,
        Some(_) if catalog.incomplete => None,
        Some(_) => Some(("closed", Some(close_reason(target, catalog)))),
        None => Some(("closed", Some("cleared"))),
    }
}

/// An own target of an owner with a stopped agent stays open: that agent's roster is unseen and
/// may still list the model, so absence from the readable rosters does not mean it is unused.
fn held_open(target: &str, catalog: &NoticeCatalog) -> bool {
    let Some(rest) = target.strip_prefix("own\u{1f}") else {
        return false;
    };
    let connection = rest.split('\u{1f}').next().unwrap_or("");
    catalog.stopped_connections.contains(connection)
}

async fn agent_owner(pool: &sqlx::SqlitePool, agent: &str) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
            .bind(agent)
            .fetch_optional(pool)
            .await?,
    )
}

type NoticeDelivery = (
    &'static str,
    &'static str,
    String,
    Option<&'static str>,
    bool,
);

fn notice_text(row: &HealthNoticeRow, catalog: &NoticeCatalog) -> Option<NoticeDelivery> {
    let name = target_name(catalog, &row.target);
    match row.state.as_str() {
        "inactive" => {
            let reason = match row.reason.as_deref() {
                Some("quota_exhausted") => "usage limit reached",
                Some("invalid_credentials") => "sign-in refused",
                Some("model_unavailable") => "model unavailable",
                Some("transient") => "temporary error",
                _ => "not working",
            };
            Some((
                "model_inactive",
                "warning",
                format!("{name} is not working ({reason})."),
                Some("check_model"),
                false,
            ))
        }
        "recovered" => Some((
            "model_recovered",
            "info",
            format!("{name} is working again."),
            None,
            true,
        )),
        "closed" => {
            let message = match row.reason.as_deref() {
                Some("deleted") => format!("{name} was deleted. It is no longer checked."),
                Some("revoked") => format!("{name} was revoked. It is no longer checked."),
                Some("unused") => format!("{name} is no longer used. It is no longer checked."),
                Some("changed") => format!("{name} was changed. It is no longer checked."),
                Some("cleared") => format!("{name} was cleared. It is checked again."),
                Some("replaced") => format!("{name} failed again. This entry was replaced."),
                _ => format!("{name} is no longer checked."),
            };
            Some(("model_closed", "info", message, None, true))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_reasons_follow_the_connection_and_platform_entries() {
        let mut catalog = NoticeCatalog::default();
        catalog.connections.insert("alive".into(), false);
        catalog.connections.insert("gone".into(), true);
        catalog.platform_entries.insert("beam".into());
        let own = |connection: &str| format!("own\u{1f}{connection}\u{1f}model");
        assert_eq!(close_reason(&own("missing"), &catalog), "deleted");
        assert_eq!(close_reason(&own("gone"), &catalog), "revoked");
        assert_eq!(close_reason(&own("alive"), &catalog), "unused");
        assert_eq!(
            close_reason("catalog\u{1f}platform:beam", &catalog),
            "unused"
        );
        assert_eq!(
            close_reason("catalog\u{1f}platform:other", &catalog),
            "deleted"
        );
    }

    #[test]
    fn notice_text_names_the_model_and_its_state() {
        let mut catalog = NoticeCatalog::default();
        catalog
            .names
            .insert("own\u{1f}c\u{1f}m".into(), "Beam".into());
        let row = |state: &str, reason: Option<&str>| HealthNoticeRow {
            target: "own\u{1f}c\u{1f}m".into(),
            outage: 10,
            user_id: "u".into(),
            role: "owner".into(),
            reference: "model_health:10:own".into(),
            state: state.into(),
            reason: reason.map(str::to_owned),
            user_state: None,
        };
        let (kind, _, message, action, read) =
            notice_text(&row("inactive", Some("quota_exhausted")), &catalog).unwrap();
        assert_eq!(
            (kind, action, read),
            ("model_inactive", Some("check_model"), false)
        );
        assert!(message.contains("Beam is not working"));
        let (kind, _, message, action, read) =
            notice_text(&row("recovered", None), &catalog).unwrap();
        assert_eq!((kind, action, read), ("model_recovered", None, true));
        assert_eq!(message, "Beam is working again.");
        let (kind, _, message, action, read) =
            notice_text(&row("closed", Some("revoked")), &catalog).unwrap();
        assert_eq!((kind, action, read), ("model_closed", None, true));
        assert!(message.contains("revoked"));
    }

    #[test]
    fn a_stopped_agents_owner_keeps_own_entries_open_only() {
        use webagent_models::health::HealthReason;
        let own = HealthRecord::failed_at(
            "own\u{1f}connection\u{1f}model",
            HealthReason::Transient,
            100,
        );
        let platform =
            HealthRecord::failed_at("catalog\u{1f}platform:beam", HealthReason::Transient, 100);
        let mut catalog = NoticeCatalog::default();
        catalog.connections.insert("connection".into(), false);
        catalog.stopped_connections.insert("connection".into());
        catalog.platform_entries.insert("beam".into());
        assert_eq!(
            open_entry_next(&own.target, 100, Some(&own), &catalog),
            None
        );
        assert_eq!(
            open_entry_next(&platform.target, 100, Some(&platform), &catalog),
            Some(("closed", Some("unused")))
        );
    }

    #[test]
    fn an_unreadable_catalog_leaves_an_absent_target_open() {
        use webagent_models::health::HealthReason;
        let record = HealthRecord::failed_at(
            "own\u{1f}connection\u{1f}model",
            HealthReason::Transient,
            100,
        );
        let mut catalog = NoticeCatalog::default();
        catalog.incomplete = true;
        assert_eq!(
            open_entry_next(&record.target, 100, Some(&record), &catalog),
            None
        );
        catalog.incomplete = false;
        assert_eq!(
            open_entry_next(&record.target, 100, Some(&record), &catalog),
            Some(("closed", Some("deleted")))
        );
    }
}
