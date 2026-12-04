//! The Model page's shared draft: one stored document per agent whose revision fences
//! concurrent managers. Runs keep reading the live roster and thresholds until Publish.
use crate::compaction::{
    compaction_fits, limits, AgentCompaction, AppDefaults, Limits, ModelCompaction, ModelDraft,
    ModelWindow,
};
use crate::model_selection::{AgentModels, Catalog, ModelRole};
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

const CATALOG_KEY: &str = "model_selection:catalog:v1";
/// Recorded once the System-to-Compaction starting copy has run.
const COMPACTION_COPY_KEY: &str = "model_selection:compaction_from_system:v1";
/// The live compaction policy file, read for its output allowance.
const LIVE_COMPACTION: &str = "config/context/context-compaction.json";

/// The roster's text models as the publish checks see them: display name, context window and
/// output maximum from the live provider files. `catalog` must hold the roster's entries
/// (offered models included); a model without text capability is left out.
pub fn windows(catalog: &Catalog, roster: &AgentModels) -> BTreeMap<String, ModelWindow> {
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
            ModelWindow {
                name: entry.display_name.clone(),
                context_tokens: crate::providers::context(provider, &entry.upstream_model),
                max_output_tokens: crate::providers::max_output(provider, &entry.upstream_model),
            },
        );
    }
    windows
}

/// Store `row` as `entry`'s compaction row; a blank row is dropped.
fn set_row(roster: &mut AgentModels, entry: &str, row: ModelCompaction) {
    if row.is_blank() {
        roster.compaction.remove(entry);
    } else {
        roster.compaction.insert(entry.to_owned(), row);
    }
}

/// The live app file's verbatim tail, summary allowance and output allowance (the values a
/// draft may leave blank).
fn app_defaults() -> Result<AppDefaults> {
    let file = webagent_configuration::live::json(LIVE_COMPACTION, 64 * 1024, |_| Ok(()))?;
    let tokens = |name: &str| {
        file.get(name)
            .and_then(serde_json::Value::as_u64)
            .and_then(|tokens| usize::try_from(tokens).ok())
    };
    match (tokens("tail_tokens"), tokens("summary_tokens")) {
        (Some(tail_tokens), Some(summary_tokens)) => Ok(AppDefaults {
            tail_tokens,
            summary_tokens,
            output_tokens: tokens("output_tokens"),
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
    /// of `settings` (the agent-wide settings), the limits would not fit the model's window, or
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
        let floor = settings
            .tail_tokens
            .unwrap_or(defaults.tail_tokens)
            .saturating_add(settings.summary_tokens.unwrap_or(defaults.summary_tokens));
        let mut tx = self.models_pool().begin().await?;
        sqlx::query("UPDATE docs SET value=value WHERE key=?")
            .bind(CATALOG_KEY)
            .execute(&mut *tx)
            .await?;
        let mut catalog = self.read_catalog_connection(&mut tx).await?;
        let Some(mut roster) = catalog.agent_models.get(agent).cloned() else {
            bail!("Agent model roster required");
        };
        if expected.is_some_and(|expected| expected != roster.revision) {
            bail!("The agent's models changed; review the setting again");
        }
        let previous = roster.revision;
        let windows = windows(&catalog, &roster);
        let Some(window) = windows.get(entry).cloned() else {
            bail!("The model is not a text model of this agent");
        };
        let mut row = roster.compaction.get(entry).cloned().unwrap_or_default();
        let before = limits(Some(&row), &window, output);
        change(&mut row, before.as_ref());
        row.validate()?;
        if let Some(changed) = limits(Some(&row), &window, output) {
            if changed.trigger_tokens <= floor
                || changed.trigger_tokens > changed.ceiling_tokens
                || changed
                    .usable_tokens
                    .is_some_and(|usable| changed.ceiling_tokens > usable)
            {
                bail!(
                    "{}'s limits must keep the verbatim tail plus the summary allowance \
                     ({floor} tokens) below its trigger, the trigger at or below its ceiling, and \
                     the ceiling within its context window less its output allowance",
                    window.name
                );
            }
        }
        let fits = |roster: &AgentModels| {
            roster
                .roles
                .get(&ModelRole::Compaction)
                .is_some_and(|appointed| {
                    let draft = ModelDraft {
                        roster: roster.clone(),
                        compaction: settings.clone(),
                    };
                    compaction_fits(&draft, &appointed.entry_id, &windows, &defaults)
                })
        };
        let fitted = fits(&roster);
        set_row(&mut roster, entry, row);
        if fitted && !fits(&roster) {
            bail!(
                "The Compaction model could not hold the largest ceiling on this agent plus the \
                 summary allowance; choose a larger Compaction model on the Model page first"
            );
        }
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
        self.stage_catalog_connection(&mut tx, &catalog).await?;
        tx.commit().await?;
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
                .unwrap_or_default();
            let before = limits(Some(&row), window, output);
            change(&mut row, before.as_ref());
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

    /// One-time starting copy for the Compaction role: each agent without one gets its System
    /// appointment when that model and its backups can hold the largest ceiling on the agent
    /// plus the summary allowance.
    /// Others stay unassigned (the Model page warns). Runs once per app, at startup.
    pub async fn appoint_compaction_from_system(&self) -> Result<()> {
        // Once recorded, skip the catalog write lock: it would advance the catalog revision.
        let recorded: Option<i64> = sqlx::query_scalar("SELECT 1 FROM docs WHERE key=?")
            .bind(COMPACTION_COPY_KEY)
            .fetch_optional(self.models_pool())
            .await?;
        if recorded.is_some() {
            return Ok(());
        }
        let mut tx = self.models_pool().begin().await?;
        sqlx::query("UPDATE docs SET value=value WHERE key=?")
            .bind(CATALOG_KEY)
            .execute(&mut *tx)
            .await?;
        let done: Option<i64> = sqlx::query_scalar("SELECT 1 FROM docs WHERE key=?")
            .bind(COMPACTION_COPY_KEY)
            .fetch_optional(&mut *tx)
            .await?;
        if done.is_some() {
            tx.commit().await?;
            return Ok(());
        }
        let mut catalog = self.read_catalog_connection(&mut tx).await?;
        // Without a readable app file the copy waits for the next start (no marker yet).
        let Ok(defaults) = app_defaults() else {
            tx.commit().await?;
            return Ok(());
        };
        let mut copied = Vec::new();
        for (agent, roster) in &catalog.agent_models {
            if roster.roles.contains_key(&ModelRole::Compaction) {
                continue;
            }
            let Some(system) = roster.roles.get(&ModelRole::System) else {
                continue;
            };
            let draft = ModelDraft {
                roster: roster.clone(),
                compaction: Default::default(),
            };
            let windows = windows(&catalog, roster);
            if compaction_fits(&draft, &system.entry_id, &windows, &defaults) {
                copied.push((agent.clone(), system.clone()));
            }
        }
        for (agent, system) in &copied {
            let roster = catalog
                .agent_models
                .get_mut(agent)
                .ok_or_else(|| anyhow::anyhow!("Agent roster missing"))?;
            roster.roles.insert(ModelRole::Compaction, system.clone());
            roster.revision = roster
                .revision
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("Model record revision exhausted"))?;
        }
        if !copied.is_empty() {
            catalog.revision = catalog
                .revision
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("Model catalog revision exhausted"))?;
            self.stage_catalog_connection(&mut tx, &catalog).await?;
        }
        let agents: Vec<&str> = copied.iter().map(|(agent, _)| agent.as_str()).collect();
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
            .bind(COMPACTION_COPY_KEY)
            .bind(self.seal(&serde_json::json!({ "copied": agents }))?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}
