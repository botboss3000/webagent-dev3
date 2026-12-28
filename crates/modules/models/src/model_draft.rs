//! The Model page's shared draft: one stored document per agent whose revision fences
//! concurrent managers. Runs keep reading the live roster and thresholds until Publish.
use crate::compaction::{
    limits, AgentCompaction, AppDefaults, Limits, ModelCompaction, ModelDraft, ModelWindow,
    Problem, ProblemKind,
};
use crate::model_selection::{AgentModels, Catalog, ModelRole, RoleAssignment};
use crate::platform_catalog::{Entry, Snapshot};
use crate::storage::{Repository, RuntimeStorage};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredDraft {
    /// Advances with every save; a save, publish or discard naming another revision is refused.
    pub revision: u64,
    /// The live roster revision this draft started from (0: the agent had no roster).
    pub published_revision: u64,
    pub draft: ModelDraft,
}

fn draft_key(agent: &str) -> String {
    format!("agent:{agent}:model_draft")
}

/// The live compaction policy file, read for its output allowance.
const LIVE_COMPACTION: &str = "config/context/context-compaction.json";

/// The roster's text models as the publish checks see them: display name, context limit and
/// output maximum from the live model facts, with the published Model Catalog's limits for
/// an adopted catalog model (`published`, see [`catalog_source`]). `catalog` must hold the
/// roster's entries (offered models included); a model without text capability is left out.
pub fn windows(
    catalog: &Catalog,
    roster: &AgentModels,
    published: Option<&Snapshot>,
) -> BTreeMap<String, ModelWindow> {
    let mut windows = BTreeMap::new();
    for id in &roster.entry_ids {
        let Some(entry) = catalog
            .entries
            .get(id)
            .filter(|entry| ModelRole::Standard.supported_by(entry))
        else {
            continue;
        };
        let Some(connection) = catalog.connections.get(&entry.connection_id) else {
            continue;
        };
        let provider = connection.transport.provider_id();
        windows.insert(
            id.clone(),
            ModelWindow::of(provider, &entry.upstream_model, &entry.display_name).with_catalog(
                catalog_source(catalog, id, published).map(|source| &source.compaction),
            ),
        );
    }
    windows
}

/// The published Model Catalog entry behind `id` when it is an adopted catalog model the
/// catalog still publishes. Read live: an account keeps the entry as it was when adopted.
pub fn catalog_source<'a>(
    catalog: &Catalog,
    id: &str,
    published: Option<&'a Snapshot>,
) -> Option<&'a Entry> {
    let pin = catalog.platform_sources.get(id)?;
    published?.entries.get(&pin.entry.id)
}

/// Why the catalog write would refuse the draft's new uses of models for `agent` (#435): each
/// model it adds to the roster and each model of a changed role appointment (even one already
/// on the published roster), through the write's own check (`grant_failure`). One problem per
/// model, naming which check failed and nothing about other owners or connections. A model
/// kept on the published roster in an unchanged role stays even after a grant is revoked, as
/// the write allows.
#[must_use]
pub fn grant_problems(catalog: &Catalog, agent: &str, roster: &AgentModels) -> Vec<Problem> {
    use crate::model_selection::grant_failure;
    let published = catalog.agent_models.get(agent);
    let mut problems = Vec::new();
    let mut named = std::collections::BTreeSet::new();
    for id in &roster.entry_ids {
        if published.is_some_and(|old| old.entry_ids.contains(id)) {
            continue;
        }
        if let Some(failure) = grant_failure(catalog, agent, id, None) {
            named.insert(id.clone());
            problems.push(Problem::new(
                ProblemKind::NotGranted,
                Some(id),
                failure.problem().into(),
            ));
        }
    }
    // A changed role appointment is a new use even of a model already on the roster (the
    // catalog write checks it the same way); one problem per model.
    for (role, appointment) in &roster.roles {
        if appointment.is_none()
            || published.and_then(|old| old.roles.get(role)) == Some(appointment)
            || named.contains(&appointment.entry_id)
        {
            continue;
        }
        if let Some(failure) = grant_failure(catalog, agent, &appointment.entry_id, Some(*role)) {
            named.insert(appointment.entry_id.clone());
            problems.push(Problem::new(
                ProblemKind::NotGranted,
                Some(&appointment.entry_id),
                failure.problem().into(),
            ));
        }
    }
    problems
}

/// `catalog` with the draft's entry details applied (entries it does not hold are skipped),
/// so names, capabilities and windows read as they will after Publish.
pub fn with_details(catalog: &Catalog, draft: &ModelDraft) -> Catalog {
    let mut catalog = catalog.clone();
    for (id, details) in &draft.entries {
        if let Some(entry) = catalog.entries.get_mut(id) {
            entry.display_name = details.display_name.clone();
            entry.capabilities = details.capabilities.clone();
            entry.bridge_clients = details.bridge_clients.clone();
            entry.bridge_route = details.bridge_route.clone();
            entry.auto_resume_on_usage_reset = details.auto_resume_on_usage_reset;
        }
    }
    catalog
}

/// Makes the roster's first text model its Modes default and its System default, each when
/// none is appointed. The draft save calls it only for an agent that has never had a
/// default, so the first model added to an empty list holds both.
pub fn default_first_model(roster: &mut AgentModels, catalog: &Catalog) {
    let first = roster.entry_ids.iter().find(|id| {
        catalog
            .entries
            .get(*id)
            .is_some_and(|entry| ModelRole::Standard.supported_by(entry))
    });
    let Some(id) = first.cloned() else {
        return;
    };
    for role in [ModelRole::Standard, ModelRole::SystemDefault] {
        roster
            .roles
            .entry(role)
            .or_insert_with(|| RoleAssignment::new(id.clone()));
    }
}

/// Store `row` as `entry`'s compaction row; a blank row is dropped.
fn set_row(roster: &mut AgentModels, entry: &str, row: ModelCompaction) {
    if row.is_blank() {
        roster.compaction.remove(entry);
    } else {
        roster.compaction.insert(entry.to_owned(), row);
    }
}

/// The live app file's tail and merge shares and floors, summary allowance, minimum fold and
/// output allowance (the values a draft may leave blank). Older files without a share, a floor or
/// the minimum fold use the runtime policy's own defaults (15% and 8,000 tokens).
pub(crate) fn app_defaults() -> Result<AppDefaults> {
    let file = webagent_configuration::live::json(LIVE_COMPACTION, 64 * 1024, |_| Ok(()))?;
    let tokens = |name: &str| {
        file.get(name)
            .and_then(serde_json::Value::as_u64)
            .and_then(|tokens| usize::try_from(tokens).ok())
    };
    match tokens("summary_tokens") {
        Some(summary_tokens) => Ok(AppDefaults {
            tail_percent: tokens("tail_percent").unwrap_or(15),
            tail_floor_tokens: tokens("tail_floor_tokens").unwrap_or(8_000),
            summary_tokens,
            output_tokens: tokens("output_tokens"),
            summary_reserve_tokens: tokens("summary_reserve_bytes").unwrap_or(0)
                / crate::compaction::SETTING_BYTES_PER_TOKEN,
            merge_percent: tokens("merge_percent").unwrap_or(15),
            merge_floor_tokens: tokens("merge_floor_tokens").unwrap_or(8_000),
            min_fold_tokens: tokens("min_fold_tokens").unwrap_or(8_000),
        }),
        _ => bail!("Invalid context-compaction.json"),
    }
}

impl<C: RuntimeStorage> Repository<'_, C> {
    /// The agent's stored draft, if a manager has saved one since the last Publish.
    pub async fn model_draft(&self, agent: &str) -> Result<Option<StoredDraft>> {
        let pool = self.storage.agent_pool(agent).await?;
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(draft_key(agent))
            .fetch_optional(&pool)
            .await?;
        let Some(raw) = raw else {
            return Ok(None);
        };
        let stored: StoredDraft =
            serde_json::from_value(self.storage.unseal_agent_for(agent, &raw)?)?;
        if stored.draft.roster.agent_id != agent {
            bail!("Model draft identity mismatch");
        }
        Ok(Some(stored))
    }

    /// Save `draft` when `expected` is the stored draft's revision (0: none stored). A new
    /// draft records `live_revision` as the roster revision it started from. `None` when
    /// another manager saved, published or discarded first.
    pub async fn save_model_draft(
        &self,
        agent: &str,
        draft: &ModelDraft,
        expected: u64,
        live_revision: u64,
    ) -> Result<Option<StoredDraft>> {
        let pool = self.storage.agent_pool(agent).await?;
        let mut tx = pool.begin().await?;
        // Take the write lock before reading the revision, including the first insert.
        sqlx::query("UPDATE docs SET value=value WHERE key=?")
            .bind(draft_key(agent))
            .execute(&mut *tx)
            .await?;
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(draft_key(agent))
            .fetch_optional(&mut *tx)
            .await?;
        let previous: Option<StoredDraft> = match raw {
            Some(raw) => Some(serde_json::from_value(
                self.storage.unseal_agent_for(agent, &raw)?,
            )?),
            None => None,
        };
        if previous.as_ref().map_or(0, |stored| stored.revision) != expected {
            return Ok(None);
        }
        let stored = StoredDraft {
            revision: expected
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("Model draft revision exhausted"))?,
            published_revision: previous.map_or(live_revision, |stored| stored.published_revision),
            draft: draft.clone(),
        };
        let value = serde_json::to_value(&stored)?;
        sqlx::query(
            "INSERT INTO docs(key,value) VALUES(?,?) \
             ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        )
        .bind(draft_key(agent))
        .bind(self.storage.seal_agent_for(agent, &value)?)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Some(stored))
    }

    /// Remove the agent's draft when `expected` is its revision. `false` when none is stored
    /// or another manager changed it first.
    pub async fn delete_model_draft(&self, agent: &str, expected: u64) -> Result<bool> {
        let pool = self.storage.agent_pool(agent).await?;
        let mut tx = pool.begin().await?;
        sqlx::query("UPDATE docs SET value=value WHERE key=?")
            .bind(draft_key(agent))
            .execute(&mut *tx)
            .await?;
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(draft_key(agent))
            .fetch_optional(&mut *tx)
            .await?;
        let Some(raw) = raw else {
            return Ok(false);
        };
        let stored: StoredDraft =
            serde_json::from_value(self.storage.unseal_agent_for(agent, &raw)?)?;
        if stored.revision != expected {
            return Ok(false);
        }
        sqlx::query("DELETE FROM docs WHERE key=?")
            .bind(draft_key(agent))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }

    /// Change `entry`'s compaction row on `agent`'s live roster under the catalog write lock,
    /// while the roster is at revision `expected` (any revision when `None`). `change` gets the
    /// row and the model's effective limits before it. Applies from each chat's next model
    /// call. Refused when the trigger would not exceed the verbatim tail plus summary allowance
    /// of `settings` (the agent-wide settings), the limits would not fit the model's ceiling, or
    /// the Compaction model could hold every ceiling on the agent before and no longer would.
    /// A Model page draft started from the roster as it was gets the same change and moves its
    /// base to the new revision (best effort), so it does not go stale. Returns that revision.
    pub async fn update_model_compaction(
        &self,
        agent: &str,
        entry: &str,
        expected: Option<u64>,
        settings: &AgentCompaction,
        change: impl Fn(&mut ModelCompaction, Option<&Limits>),
    ) -> Result<u64> {
        let defaults = app_defaults()?;
        let output = defaults.output_tokens;
        let summary = settings.summary_tokens.unwrap_or(defaults.summary_tokens);
        // Read before the write lock: the catalog's limits for an adopted catalog model.
        let platform = self.platform_roster().await?;
        let owner = self.agent_owner_id(agent).await?;
        let locked = self
            .lock_partition(&owner, Some([agent.to_owned()].into()))
            .await?;
        let mut catalog = locked.previous.clone();
        let Some(mut roster) = catalog.agent_models.get(agent).cloned() else {
            bail!("Agent model roster required");
        };
        if expected.is_some_and(|expected| expected != roster.revision) {
            bail!("The agent's models changed; review the setting again");
        }
        let previous = roster.revision;
        let windows = windows(
            &catalog,
            &roster,
            platform.as_ref().and_then(|r| r.published()),
        );
        let Some(window) = windows.get(entry).cloned() else {
            bail!("The model is not a text model of this agent");
        };
        let mut row = roster
            .compaction
            .get(entry)
            .cloned()
            .unwrap_or_default()
            .agent_row();
        let before = limits(Some(&row), &window, output, settings);
        change(&mut row, before.as_ref());
        row = row.agent_row();
        row.validate()?;
        if let Some(changed) = limits(Some(&row), &window, output, settings) {
            let floor = crate::compaction::tail_tokens(&changed, settings, &defaults)
                .saturating_add(summary);
            if changed.trigger_tokens <= floor || changed.trigger_tokens > changed.fold_tokens {
                bail!(
                    "{}'s limits must keep the verbatim tail plus the summary allowance \
                     ({floor} tokens) below its trigger, and the trigger at or below 98% of \
                     its ceiling less its output reservation",
                    window.name
                );
            }
        }
        set_row(&mut roster, entry, row);
        roster.revision = roster
            .revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Model record revision exhausted"))?;
        let revision = roster.revision;
        catalog.agent_models.insert(agent.to_owned(), roster);
        catalog.revision = catalog
            .revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Model catalog revision exhausted"))?;
        self.commit_partition(locked, &catalog).await?;
        // A second write, like Publish's: the live change stands even when the draft's fails.
        if let Err(error) = self
            .rebase_model_draft(agent, entry, (previous, revision), &window, output, &change)
            .await
        {
            tracing::warn!(agent_id = %agent, %error, "Model draft not rebased after a row change");
        }
        Ok(revision)
    }

    /// Carry a live row change into the agent's stored draft when that draft started from the
    /// roster as it was (`revisions.0`): the same change to the draft's row, and its base moved
    /// to the new live revision (`revisions.1`). A draft already behind the live roster stays
    /// as it is (stale), and one without the model only moves its base. The draft's revision
    /// advances, so a manager holding the earlier one reloads it.
    async fn rebase_model_draft(
        &self,
        agent: &str,
        entry: &str,
        (previous, revision): (u64, u64),
        window: &ModelWindow,
        output: Option<usize>,
        change: &impl Fn(&mut ModelCompaction, Option<&Limits>),
    ) -> Result<()> {
        let Some(mut stored) = self.model_draft(agent).await? else {
            return Ok(());
        };
        if stored.published_revision != previous {
            return Ok(());
        }
        let expected = stored.revision;
        if stored.draft.roster.entry_ids.iter().any(|id| id == entry) {
            let mut row = stored
                .draft
                .roster
                .compaction
                .get(entry)
                .cloned()
                .unwrap_or_default()
                .agent_row();
            let before = limits(Some(&row), window, output, &stored.draft.compaction);
            change(&mut row, before.as_ref());
            let row = row.agent_row();
            row.validate()?;
            set_row(&mut stored.draft.roster, entry, row);
        }
        stored.published_revision = revision;
        stored.revision = expected
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Model draft revision exhausted"))?;
        let pool = self.storage.agent_pool(agent).await?;
        let mut tx = pool.begin().await?;
        sqlx::query("UPDATE docs SET value=value WHERE key=?")
            .bind(draft_key(agent))
            .execute(&mut *tx)
            .await?;
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(draft_key(agent))
            .fetch_optional(&mut *tx)
            .await?;
        let Some(raw) = raw else {
            return Ok(());
        };
        let current: StoredDraft =
            serde_json::from_value(self.storage.unseal_agent_for(agent, &raw)?)?;
        // A manager saved meanwhile: their draft stands; it goes stale as before.
        if current.revision != expected {
            return Ok(());
        }
        let value = serde_json::to_value(&stored)?;
        sqlx::query("UPDATE docs SET value=? WHERE key=?")
            .bind(self.storage.seal_agent_for(agent, &value)?)
            .bind(draft_key(agent))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(id: &str, capabilities: &[&str]) -> crate::model_selection::ModelEntry {
        serde_json::from_value(
            serde_json::json!({"id":id,"owner_id":"owner","connection_id":"c",
            "upstream_model":id,"display_name":id,"capabilities":capabilities,
            "allowed_agents":["agent"],"revision":1}),
        )
        .unwrap()
    }

    /// #435: each model the draft adds is checked like the catalog write checks it, naming
    /// which grant is missing; a model already on the published roster is left alone.
    #[test]
    fn grant_problems_name_the_missing_grant() {
        let mut catalog = Catalog::default();
        for (id, granted) in [("ok", true), ("bare", false), ("cut", true), ("old", false)] {
            let mut e = entry(id, &["text"]);
            e.connection_id = id.into();
            if !granted {
                e.allowed_agents.clear();
            }
            catalog.entries.insert(id.into(), e);
            let connection: crate::model_selection::Connection =
                serde_json::from_value(serde_json::json!({"id":id,"owner_id":"owner",
                "transport":"openai_subscription","credential_ref":"credential:x",
                "allowed_agents":["agent"],"revision":1,"revoked":id == "cut"}))
                .unwrap();
            catalog.connections.insert(id.into(), connection);
        }
        let roster = |ids: &[&str]| -> AgentModels {
            serde_json::from_value(serde_json::json!({"agent_id":"agent","owner_id":"owner",
                "entry_ids":ids,"roles":{},"revision":1}))
            .unwrap()
        };
        catalog
            .agent_models
            .insert("agent".into(), roster(&["old"]));
        let found = grant_problems(
            &catalog,
            "agent",
            &roster(&["old", "ok", "bare", "cut", "gone"]),
        );
        let named: Vec<(&str, &str)> = found
            .iter()
            .map(|p| (p.entry_id.as_deref().unwrap(), p.message.as_str()))
            .collect();
        assert_eq!(named.len(), 3, "{named:?}");
        assert!(named[0].0 == "bare" && named[0].1.contains("not granted to this agent"));
        assert!(named[1].0 == "cut" && named[1].1.contains("revoked"));
        assert!(named[2].0 == "gone" && named[2].1.contains("not in the catalog"));
        assert!(found.iter().all(|p| p.kind == ProblemKind::NotGranted));
        assert!(
            named[0].1.contains("My models"),
            "a step an owner can take: {named:?}"
        );
        // A model already on the published roster, its connection revoked, newly appointed to
        // a role: named once, though it was on the roster.
        catalog
            .entries
            .get_mut("old")
            .unwrap()
            .allowed_agents
            .insert("agent".into());
        catalog.connections.get_mut("old").unwrap().revoked = true;
        let mut appointed = roster(&["old"]);
        appointed
            .roles
            .insert(ModelRole::Standard, RoleAssignment::new("old"));
        appointed
            .roles
            .insert(ModelRole::SystemDefault, RoleAssignment::new("old"));
        let found = grant_problems(&catalog, "agent", &appointed);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].entry_id.as_deref(), Some("old"));
        assert!(found[0].message.contains("revoked"));
        // An unchanged appointment is left alone, as the write leaves it.
        catalog
            .agent_models
            .insert("agent".into(), appointed.clone());
        assert!(grant_problems(&catalog, "agent", &appointed).is_empty());
        // A connection not granted to the agent is named as such.
        catalog
            .connections
            .get_mut("ok")
            .unwrap()
            .allowed_agents
            .clear();
        let found = grant_problems(&catalog, "agent", &roster(&["old", "ok"]));
        assert!(
            found[0].message.contains("connection is not granted"),
            "{found:?}"
        );
    }

    #[test]
    fn the_first_text_model_becomes_default() {
        let mut catalog = Catalog::default();
        for e in [entry("voice", &["voice"]), entry("text", &["text"])] {
            catalog.entries.insert(e.id.clone(), e);
        }
        let mut roster: AgentModels =
            serde_json::from_value(serde_json::json!({"agent_id":"agent",
            "owner_id":"owner","entry_ids":[],"roles":{},"revision":1}))
            .unwrap();
        default_first_model(&mut roster, &catalog);
        assert!(roster.roles.is_empty(), "an empty list has no Default");
        roster.entry_ids = vec!["voice".into(), "text".into()];
        default_first_model(&mut roster, &catalog);
        assert_eq!(
            roster.roles[&ModelRole::Standard],
            RoleAssignment::new("text")
        );
        assert_eq!(
            roster.roles[&ModelRole::SystemDefault],
            RoleAssignment::new("text")
        );
        // Appointed defaults are kept.
        roster.entry_ids.insert(0, "other".into());
        catalog
            .entries
            .insert("other".into(), entry("other", &["text"]));
        default_first_model(&mut roster, &catalog);
        assert_eq!(
            roster.roles[&ModelRole::Standard],
            RoleAssignment::new("text")
        );
    }
}
