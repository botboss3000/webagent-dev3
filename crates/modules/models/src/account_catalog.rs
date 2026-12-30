//! Caller catalog projections and preferences. No connection or credential is client writable here.
use crate::catalog_switch::{
    closed, covers, label, offered, payer_reader, text, CatalogBlocked, CatalogReason,
    OwnerCatalog, Stage,
};
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use webagent_access::{Principal, Tier};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub revision: u64,
    pub selected_platform_ids: BTreeSet<String>,
    pub aliases: BTreeMap<String, String>,
    pub default_entry_id: Option<String>,
}
impl Preferences {
    fn validate(&self) -> Result<()> {
        if self.selected_platform_ids.len() > 256
            || self.aliases.len() > 512
            || self
                .selected_platform_ids
                .iter()
                .chain(self.aliases.keys())
                .any(|id| id.len() > 256 || id.is_empty() || id.chars().any(char::is_control))
            || self.aliases.values().any(|name| {
                name.trim().is_empty() || name.len() > 200 || name.chars().any(char::is_control)
            })
        {
            bail!("Invalid account model preferences");
        }
        Ok(())
    }
}
pub fn platform_id(entry: &str) -> String {
    format!("platform:{entry}")
}
pub fn byo_id(entry: &str) -> String {
    format!("byo:{entry}")
}
/// Client input names only an opaque choice; provider and credential references
/// are deliberately absent. Keep this separate from writable model records.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub origin: Origin,
    pub entry_id: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    Platform,
    Byo,
}

/// Internal resolver result, never serialized into an account projection.
#[derive(Clone, Debug)]
pub enum ResolvedSource {
    Platform {
        publication_revision: u64,
        entry: crate::platform_catalog::Entry,
    },
    Byo {
        entry: crate::model_selection::ModelEntry,
        connection: crate::model_selection::Connection,
    },
}
impl<C: crate::storage::RuntimeStorage> crate::storage::Repository<'_, C> {
    /// The live tier of an active account.
    async fn catalog_tier(&self, user: &str) -> Result<Tier> {
        let account = self
            .access()
            .account_by_id(user)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Account unavailable"))?;
        let principal = Principal::from_account(&account)?;
        if !principal.active() {
            bail!("Account inactive");
        }
        self.access()
            .entitlement_tier(&principal.tier_id)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Tier unavailable"))
    }
    /// The live tier of an active account and what its agents may do with catalog models: the
    /// same rule as `LiveAccess::owner_catalog`, for choices made before an agent is named
    /// (`catalog_switch::offered`, which does not ask whether billing is away right now).
    async fn catalog_account(&self, user: &str) -> Result<(Tier, OwnerCatalog)> {
        let tier = self.catalog_tier(user).await?;
        let catalog = self.access().owner_catalog(user).await?;
        Ok((tier, catalog))
    }
    /// Why `user`, who pays and has `catalog`, cannot choose a catalog model now, in the switch's
    /// own words. `closed`: it is one for administrators only.
    async fn choice_refused(
        &self,
        user: &str,
        catalog: &OwnerCatalog,
        closed: bool,
    ) -> Result<anyhow::Error> {
        let reader = payer_reader(&self.access(), user).await?;
        let reason = if closed {
            CatalogReason::AdminsOnly
        } else {
            catalog.reason.unwrap_or(CatalogReason::NotIncluded)
        };
        Ok(anyhow::Error::msg(text(reason, Stage::Refused, reader)))
    }
    /// Rehydrate an account choice from live authority. This is not an adoption
    /// grant: the caller must additionally check management authority and persist
    /// the agent appointment atomically. Never reuse an agent projection here.
    pub async fn resolve_account_model_source(
        &self,
        user: &str,
        source: &Source,
    ) -> Result<ResolvedSource> {
        let tier = self.catalog_tier(user).await?;
        match source.origin {
            // Every active account may use every published app catalog model.
            Origin::Platform => {
                let entry_id = source
                    .entry_id
                    .strip_prefix("platform:")
                    .filter(|id| webagent_access::valid_id(id))
                    .ok_or_else(|| anyhow::anyhow!("Invalid platform source"))?;
                let roster = self
                    .platform_roster()
                    .await?
                    .ok_or_else(|| anyhow::anyhow!("Platform source unavailable"))?;
                let publication = roster
                    .published()
                    .ok_or_else(|| anyhow::anyhow!("Platform catalog unpublished"))?;
                let entry = publication
                    .entries
                    .get(entry_id)
                    .ok_or_else(|| anyhow::anyhow!("Platform entry unavailable"))?;
                Ok(ResolvedSource::Platform {
                    publication_revision: publication.revision,
                    entry: entry.clone(),
                })
            }
            Origin::Byo => {
                let id = source
                    .entry_id
                    .strip_prefix("byo:")
                    .ok_or_else(|| anyhow::anyhow!("Invalid BYO source"))?;
                let catalog = self.model_catalog_of(user).await?;
                let entry = catalog
                    .entries
                    .get(id)
                    .filter(|e| e.owner_id == user && tier.allows_own_models())
                    .ok_or_else(|| anyhow::anyhow!("BYO source unavailable"))?;
                let connection = catalog
                    .connections
                    .get(&entry.connection_id)
                    .filter(|c| c.owner_id == user && !c.revoked)
                    .ok_or_else(|| anyhow::anyhow!("BYO connection unavailable"))?;
                Ok(ResolvedSource::Byo {
                    entry: entry.clone(),
                    connection: connection.clone(),
                })
            }
        }
    }
    pub async fn account_model_preferences(&self, user: &str) -> Result<Preferences> {
        use sqlx::Row;
        if !webagent_access::valid_id(user) {
            bail!("Invalid account identity");
        }
        let db = self.user_models(user).await?;
        let row = sqlx::query("SELECT value FROM docs WHERE key=?")
            .bind(format!("account_models:v1:{user}"))
            .fetch_optional(&db.pool)
            .await?;
        let preferences: Preferences = match row {
            Some(row) => serde_json::from_value(db.unseal(&row.get::<Vec<u8>, _>("value"))?)?,
            None => Preferences::default(),
        };
        preferences.validate()?;
        Ok(preferences)
    }
    /// Safe public metadata only; drafts and shared agent credentials cannot enter the BYO lane.
    /// Catalog models are offered only while the account's agents may use them. When a plan or
    /// credit would open them, `locked_platform_models` names the rest, with `locked_label`.
    pub async fn account_model_choices(&self, user: &str) -> Result<Value> {
        let (tier, owner_catalog) = self.catalog_account(user).await?;
        let locked_label = match owner_catalog.reason.filter(|_| !owner_catalog.included) {
            Some(reason @ (CatalogReason::NoBalance | CatalogReason::UsedUp)) => {
                label(reason, payer_reader(&self.access(), user).await?)
            }
            _ => None,
        };
        let preferences = self.account_model_preferences(user).await?;
        let (mut platform, mut locked) = (Vec::new(), Vec::new());
        if let Some(snapshot) = self
            .platform_roster()
            .await?
            .as_ref()
            .and_then(|r| r.published())
        {
            for entry in snapshot.entries.values() {
                if !offered(&owner_catalog, entry) {
                    // Nothing they could buy opens a model for administrators only.
                    if locked_label.is_some() && !closed(&owner_catalog, entry) {
                        locked.push(json!({"id":platform_id(&entry.id),"origin":"platform",
                            "display_name":entry.display_name,"transport":entry.transport,
                            "capabilities":entry.capabilities}));
                    }
                    continue;
                }
                platform.push(json!({"id":platform_id(&entry.id),"origin":"platform",
                    "display_name":entry.display_name,"transport":entry.transport,"capabilities":entry.capabilities,
                    "publication_revision":snapshot.revision,
                    "configured":self.platform_credential_configured(entry).await?}));
            }
        }
        let own = self.model_catalog_of(user).await?;
        let can_byo = tier.allows_own_models();
        let mut byo = Vec::new();
        if can_byo {
            for entry in own.entries.values().filter(|e| e.owner_id == user) {
                if let Some(connection) = own
                    .connections
                    .get(&entry.connection_id)
                    .filter(|c| c.owner_id == user && !c.revoked)
                {
                    byo.push(json!({"id":byo_id(&entry.id),"origin":"byo","display_name":entry.display_name,
                        "upstream_model":entry.upstream_model,"transport":connection.transport,"capabilities":entry.capabilities}));
                }
            }
        }
        Ok(
            json!({"revision":preferences.revision,"available_platform_models":platform,"entries":byo,
            "locked_platform_models":locked,"locked_label":locked_label,
            "selected_platform_ids":preferences.selected_platform_ids,"aliases":preferences.aliases,
            "default_entry_id":preferences.default_entry_id,"can_byo":can_byo,
            "max_byo_entries":tier.model_policy.as_ref().map(|p|p.max_byo_entries)}),
        )
    }
    /// Caller authority is checked by the API; storage also rechecks live account entitlement.
    pub async fn save_account_model_preferences(
        &self,
        user: &str,
        input: &Preferences,
    ) -> Result<Preferences> {
        use sqlx::Row;
        input.validate()?;
        let choices = self.account_model_choices(user).await?;
        let mut platform: BTreeSet<String> = choices["available_platform_models"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v["id"].as_str().map(str::to_owned))
            .collect();
        // Choices saved while this account's agents could use catalog models stay as they are;
        // only a new one is refused.
        let kept = self.account_model_preferences(user).await?;
        let roster = self.platform_roster().await?;
        let not_offered: BTreeMap<String, &crate::platform_catalog::Entry> = roster
            .as_ref()
            .and_then(|roster| roster.published())
            .into_iter()
            .flat_map(|published| &published.entries)
            .map(|(id, entry)| (platform_id(id), entry))
            .filter(|(id, _)| !platform.contains(id))
            .collect();
        let added: Vec<_> = input
            .selected_platform_ids
            .difference(&kept.selected_platform_ids)
            .chain(
                input
                    .aliases
                    .keys()
                    .filter(|id| !kept.aliases.contains_key(*id)),
            )
            .chain(
                input
                    .default_entry_id
                    .iter()
                    .filter(|id| kept.default_entry_id.as_ref() != Some(*id)),
            )
            .filter_map(|id| not_offered.get(id))
            .collect();
        if !added.is_empty() {
            let catalog = self.access().owner_catalog(user).await?;
            let closed = added.iter().all(|entry| closed(&catalog, entry));
            return Err(self.choice_refused(user, &catalog, closed).await?);
        }
        platform.extend(not_offered.into_keys());
        let byo: BTreeSet<String> = choices["entries"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v["id"].as_str().map(str::to_owned))
            .collect();
        if !input.selected_platform_ids.is_subset(&platform)
            || input
                .aliases
                .keys()
                .any(|id| !platform.contains(id) && !byo.contains(id))
            || input
                .default_entry_id
                .as_ref()
                .is_some_and(|id| !byo.contains(id) && !input.selected_platform_ids.contains(id))
        {
            bail!("Model choice is not available to this account");
        }
        let key = format!("account_models:v1:{user}");
        let db = self.user_models(user).await?;
        let mut tx = db.pool.begin().await?;
        sqlx::query("UPDATE docs SET value=value WHERE key=?")
            .bind(&key)
            .execute(&mut *tx)
            .await?;
        let row = sqlx::query("SELECT value FROM docs WHERE key=?")
            .bind(&key)
            .fetch_optional(&mut *tx)
            .await?;
        let previous: Preferences = match row {
            Some(row) => serde_json::from_value(db.unseal(&row.get::<Vec<u8>, _>("value"))?)?,
            None => Preferences::default(),
        };
        if previous.revision != input.revision {
            bail!("Account catalog revision changed");
        }
        let mut saved = input.clone();
        saved.revision = input
            .revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
            .bind(key).bind(db.seal(&serde_json::to_value(&saved)?)?).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(saved)
    }
    /// Deletes one of the caller's own saved (BYO) models: it leaves every agent
    /// roster, role and backup slot, then the entry itself. The connection and its
    /// credential stay, so other models on that connection keep working.
    pub async fn delete_byo_entry(&self, user: &str, source_id: &str) -> Result<Value> {
        let id = source_id
            .strip_prefix("byo:")
            .ok_or_else(|| anyhow::anyhow!("Invalid BYO source"))?;
        // Every agent the user owns: only those can list the user's entries.
        let mut locked = self.lock_partition(user, None).await?;
        let mut catalog = locked.previous.clone();
        if catalog.platform_sources.contains_key(id)
            || catalog.entries.get(id).is_none_or(|e| e.owner_id != user)
        {
            bail!("Not one of this account's saved models");
        }
        let mut agents = Vec::new();
        for roster in catalog.agent_models.values_mut() {
            let before = roster.clone();
            roster.entry_ids.retain(|e| e != id);
            roster.efforts.remove(id);
            // A role whose model is deleted is cleared until the owner appoints another.
            roster.roles.retain(|_, role| role.entry_id != id);
            roster.prune_references();
            if *roster != before {
                roster.revision = roster
                    .revision
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
                agents.push(roster.agent_id.clone());
            }
        }
        catalog.entries.remove(id);
        catalog.revision = catalog
            .revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
        let db = locked.db.clone();
        let tx = &mut locked.tx;
        for agent in catalog.agent_models.keys() {
            sqlx::query("DELETE FROM docs WHERE key=?")
                .bind(format!("model_adoption:v1:{agent}:{id}"))
                .execute(&mut **tx)
                .await?;
        }
        let preferences_key = format!("account_models:v1:{user}");
        if let Some(row) = sqlx::query("SELECT value FROM docs WHERE key=?")
            .bind(&preferences_key)
            .fetch_optional(&mut **tx)
            .await?
        {
            use sqlx::Row;
            let mut preferences: Preferences =
                serde_json::from_value(db.unseal(&row.get::<Vec<u8>, _>("value"))?)?;
            let aliased = preferences.aliases.remove(source_id).is_some();
            let default = preferences.default_entry_id.as_deref() == Some(source_id);
            if aliased || default {
                if default {
                    preferences.default_entry_id = None;
                }
                preferences.revision = preferences
                    .revision
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
                sqlx::query("UPDATE docs SET value=? WHERE key=?")
                    .bind(db.seal(&serde_json::to_value(&preferences)?)?)
                    .bind(&preferences_key)
                    .execute(&mut **tx)
                    .await?;
            }
        }
        // The catalog's audit log records who changed what; the change itself is the owner's.
        sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES('','model_deleted',?)")
            .bind(self.seal(&json!({"actor":user,"entry_id":id,"agents":agents}))?)
            .execute(self.models_pool())
            .await?;
        self.commit_partition(locked, &catalog).await?;
        Ok(json!({"entry_id":source_id,"agents":agents}))
    }
}

/// Typed adoption input. Upstream/provider/credential data never comes from this request.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Adoption {
    pub client_request_id: String,
    pub expected_roster_revision: u64,
    pub source: Source,
    pub alias: String,
}
impl<C: crate::storage::RuntimeStorage> crate::storage::Repository<'_, C> {
    /// Caller serializes policy mutations with the application gate. Catalog grants,
    /// local alias/provenance and retry receipt commit together in the application DB.
    /// Safe roster-local metadata only. Authority and current roster membership
    /// are mandatory; stale adoption documents never confer availability.
    pub async fn agent_model_adoptions(&self, user: &str, agent: &str) -> Result<Value> {
        use sqlx::Row;
        let authority = self.agent_authority(user, agent).await?;
        if authority["can_manage"] != true && !self.live_access(user, agent).await?.admitted() {
            bail!("Agent access required");
        }
        let catalog = self.agent_model_catalog(agent).await?;
        let db = self.user_models(&catalog.owner_id).await?;
        let mut result = serde_json::Map::new();
        if let Some(roster) = catalog.agent_models.get(agent) {
            for id in &roster.entry_ids {
                let Some(entry) = catalog.entries.get(id) else {
                    continue;
                };
                if !entry.allowed_agents.contains(agent) {
                    continue;
                }
                let Some(connection) = catalog.connections.get(&entry.connection_id) else {
                    continue;
                };
                if connection.revoked || !connection.allowed_agents.contains(agent) {
                    continue;
                }
                let access = self.live_access(user, agent).await?;
                if authority["can_manage"] != true {
                    if let Some(pin) = catalog.platform_sources.get(id) {
                        let source = Source {
                            origin: Origin::Platform,
                            entry_id: platform_id(&pin.entry.id),
                        };
                        if self
                            .resolve_account_model_source(user, &source)
                            .await
                            .is_err()
                        {
                            continue;
                        }
                    } else if !access.model_allowed(&entry.upstream_model, &connection.owner_id) {
                        continue;
                    }
                }
                let row = sqlx::query("SELECT value FROM docs WHERE key=?")
                    .bind(format!("model_adoption:v1:{agent}:{id}"))
                    .fetch_optional(&db.pool)
                    .await?;
                if let Some(row) = row {
                    let value = db.unseal(&row.get::<Vec<u8>, _>("value"))?;
                    // Closed projection: do not forward arbitrary stored fields.
                    result.insert(id.clone(),json!({"origin":value["origin"],"alias":value["alias"],"source_id":value["source_id"]}));
                }
            }
        }
        Ok(Value::Object(result))
    }
    /// Only creation calls this path. Existing rosters, including cleared roles,
    /// are never reseeded; adoption and the initial appointment share one commit.
    pub async fn seed_new_agent_default(&self, user: &str, agent: &str) -> Result<bool> {
        let catalog = self.agent_model_catalog(agent).await?;
        if let Some(roster) = catalog.agent_models.get(agent) {
            return Ok(roster
                .roles
                .contains_key(&crate::model_selection::ModelRole::Standard));
        }
        let preferences = self.account_model_preferences(user).await?;
        let Some(id) = preferences.default_entry_id else {
            return Ok(false);
        };
        let source = Source {
            origin: if id.starts_with("platform:") {
                Origin::Platform
            } else {
                Origin::Byo
            },
            entry_id: id.clone(),
        };
        let resolved = match self.resolve_account_model_source(user, &source).await {
            Ok(value) => value,
            Err(_) => return Ok(false),
        };
        let name = match resolved {
            // An owner who may not use the model starts with no model, not with a refusal.
            ResolvedSource::Platform { entry, .. }
                if !offered(&self.catalog_account(user).await?.1, &entry) =>
            {
                return Ok(false)
            }
            ResolvedSource::Platform { entry, .. } => entry.display_name,
            ResolvedSource::Byo { entry, .. } => entry.display_name,
        };
        let input = Adoption {
            client_request_id: "new-agent-default-v1".into(),
            expected_roster_revision: 0,
            source,
            alias: preferences.aliases.get(&id).cloned().unwrap_or(name),
        };
        self.adopt_account_source(user, agent, &input, true).await?;
        Ok(true)
    }
    pub async fn adopt_byo_source(
        &self,
        user: &str,
        agent: &str,
        input: &Adoption,
    ) -> Result<Value> {
        self.adopt_account_source(user, agent, input, false).await
    }
    async fn adopt_account_source(
        &self,
        user: &str,
        agent: &str,
        input: &Adoption,
        initial_standard: bool,
    ) -> Result<Value> {
        use crate::model_selection::AgentModels;
        use sqlx::Row;
        if input.client_request_id.is_empty()
            || input.client_request_id.len() > 128
            || input.client_request_id.chars().any(char::is_control)
            || input.alias.trim().is_empty()
            || input.alias.len() > 200
            || input.alias.chars().any(char::is_control)
        {
            bail!("Invalid adoption input");
        }
        let authority = self.agent_authority(user, agent).await?;
        if authority["can_manage"] != true {
            bail!("Agent management required");
        }
        // Only the agent's owner adds models to it, from their own partition (owner decision
        // 2026-12-04); agent administrators manage the rest of the agent.
        if authority["owner_id"].as_str() != Some(user) {
            bail!("Only the agent's owner adds models");
        }
        let resolved = self
            .resolve_account_model_source(user, &input.source)
            .await?;
        let owner_catalog = self.catalog_account(user).await?.1;
        let platform_pin = match &resolved {
            ResolvedSource::Platform { entry, .. } if !offered(&owner_catalog, entry) => {
                let closed = closed(&owner_catalog, entry);
                return Err(self.choice_refused(user, &owner_catalog, closed).await?);
            }
            ResolvedSource::Platform { .. } => {
                Some(self.pin_platform_source(user, &input.source).await?)
            }
            _ => None,
        };
        // A catalog model's backups (and theirs) come with it, each only when this owner may
        // use it; the others are skipped.
        let mut backups = Vec::new();
        if let Some(pin) = &platform_pin {
            let mut queue = pin.entry.backups.clone();
            let mut seen = BTreeSet::from([pin.entry.id.clone()]);
            while !queue.is_empty() {
                let id = queue.remove(0);
                if backups.len() + 1 >= crate::model_selection::MAX_CANDIDATES
                    || !seen.insert(id.clone())
                {
                    continue;
                }
                let backup_source = Source {
                    origin: Origin::Platform,
                    entry_id: platform_id(&id),
                };
                let Ok(ResolvedSource::Platform { entry, .. }) = self
                    .resolve_account_model_source(user, &backup_source)
                    .await
                else {
                    continue;
                };
                if !offered(&owner_catalog, &entry) {
                    continue;
                }
                let Ok(backup_pin) = self.pin_platform_source(user, &backup_source).await else {
                    continue;
                };
                queue.extend(backup_pin.entry.backups.iter().cloned());
                let (backup, backup_connection) = adopted_records(entry);
                backups.push((backup, backup_connection, backup_pin));
            }
        }
        let (source, source_connection) = match resolved {
            ResolvedSource::Byo { entry, connection } => (entry, connection),
            ResolvedSource::Platform { entry, .. } => adopted_records(entry),
        };
        let receipt_key = format!(
            "receipt:model-adoption:{user}:{agent}:{}",
            input.client_request_id
        );
        let digest = webagent_configuration::digest(&serde_json::to_value(input)?);
        // The owner's partition (`user` is the agent's owner, checked above), with this agent's
        // roster, under its write lock.
        let mut locked = self
            .lock_partition(user, Some([agent.to_owned()].into()))
            .await?;
        let db = locked.db.clone();
        if let Some(row) = sqlx::query("SELECT value FROM docs WHERE key=?")
            .bind(&receipt_key)
            .fetch_optional(&mut *locked.tx)
            .await?
        {
            let receipt = db.unseal(&row.get::<Vec<u8>, _>("value"))?;
            if receipt["digest"] != digest {
                bail!("Request identifier reused with different adoption");
            }
            return Ok(receipt["result"].clone());
        }
        let mut catalog = locked.previous.clone();
        if let Some(pin) = &platform_pin {
            if let Some(existing) = catalog.entries.get(&source.id) {
                if existing.owner_id != "platform_catalog"
                    || existing.connection_id != source_connection.id
                {
                    bail!("Platform identity collision");
                }
            }
            catalog
                .entries
                .entry(source.id.clone())
                .or_insert_with(|| source.clone());
            catalog
                .connections
                .entry(source_connection.id.clone())
                .or_insert_with(|| source_connection.clone());
            catalog
                .platform_sources
                .insert(source.id.clone(), pin.clone());
        } else if catalog.entries.get(&source.id) != Some(&source)
            || catalog.connections.get(&source_connection.id) != Some(&source_connection)
        {
            bail!("Source changed; reload before adopting");
        }
        let previous_revision = catalog
            .agent_models
            .get(agent)
            .map_or(0, |roster| roster.revision);
        if previous_revision != input.expected_roster_revision {
            bail!("Agent roster revision changed");
        }
        let entry = catalog
            .entries
            .get_mut(&source.id)
            .ok_or_else(|| anyhow::anyhow!("Source changed; reload before adopting"))?;
        if entry.allowed_agents.insert(agent.into()) {
            entry.revision = entry
                .revision
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
        }
        let connection = catalog
            .connections
            .get_mut(&source_connection.id)
            .ok_or_else(|| anyhow::anyhow!("Source changed; reload before adopting"))?;
        if connection.allowed_agents.insert(agent.into()) {
            connection.revision = connection
                .revision
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
        }
        let mut backup_ids = Vec::new();
        for (backup, backup_connection, backup_pin) in &backups {
            if catalog.entries.get(&backup.id).is_some_and(|e| {
                e.owner_id != "platform_catalog" || e.connection_id != backup_connection.id
            }) {
                continue;
            }
            let entry = catalog
                .entries
                .entry(backup.id.clone())
                .or_insert_with(|| backup.clone());
            if entry.allowed_agents.insert(agent.into()) {
                entry.revision = entry
                    .revision
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
            }
            let connection = catalog
                .connections
                .entry(backup_connection.id.clone())
                .or_insert_with(|| backup_connection.clone());
            if connection.allowed_agents.insert(agent.into()) {
                connection.revision = connection
                    .revision
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
            }
            catalog
                .platform_sources
                .insert(backup.id.clone(), backup_pin.clone());
            backup_ids.push(backup.id.clone());
        }
        let roster = match catalog.agent_models.entry(agent.into()) {
            std::collections::btree_map::Entry::Occupied(roster) => roster.into_mut(),
            std::collections::btree_map::Entry::Vacant(slot) => slot.insert(AgentModels {
                retired_limits: Default::default(),
                efforts: std::collections::BTreeMap::new(),
                agent_id: agent.into(),
                owner_id: authority["owner_id"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("Agent owner unavailable"))?
                    .into(),
                entry_ids: vec![],
                roles: BTreeMap::new(),
                mode_models: Default::default(),
                aliases: BTreeMap::new(),
                compaction: BTreeMap::new(),
                revision: 0,
            }),
        };
        for id in std::iter::once(source.id.clone()).chain(backup_ids) {
            if !roster.entry_ids.contains(&id) {
                roster.entry_ids.push(id);
            }
        }
        if initial_standard {
            if previous_revision != 0 || !roster.roles.is_empty() {
                bail!("Existing roster cannot be seeded");
            }
            roster.roles.insert(
                crate::model_selection::ModelRole::Standard,
                crate::model_selection::RoleAssignment::new(source.id.clone()),
            );
        }
        roster.revision = previous_revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
        let origin = if platform_pin.is_some() {
            "platform"
        } else {
            "byo"
        };
        let result = json!({"entry_id":source.id,"origin":origin,"alias":input.alias.trim(),"roster_revision":roster.revision});
        catalog.revision = catalog
            .revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
        catalog.validate()?;
        let provenance = json!({"origin":origin,"source_id":input.source.entry_id,"adopted_by":user,"alias":input.alias.trim()});
        for (key, value) in [
            (
                format!("model_adoption:v1:{agent}:{}", source.id),
                provenance,
            ),
            (receipt_key, json!({"digest":digest,"result":result})),
        ] {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                .bind(key).bind(db.seal(&value)?).execute(&mut *locked.tx).await?;
        }
        if platform_pin.is_some() {
            let preferences_key = format!("account_models:v1:{user}");
            let row = sqlx::query("SELECT value FROM docs WHERE key=?")
                .bind(&preferences_key)
                .fetch_optional(&mut *locked.tx)
                .await?;
            let mut preferences: Preferences = match row {
                Some(row) => serde_json::from_value(db.unseal(&row.get::<Vec<u8>, _>("value"))?)?,
                None => Preferences::default(),
            };
            if preferences
                .selected_platform_ids
                .insert(input.source.entry_id.clone())
            {
                preferences.revision = preferences
                    .revision
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
                preferences.validate()?;
                sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                    .bind(preferences_key).bind(db.seal(&serde_json::to_value(preferences)?)?).execute(&mut *locked.tx).await?;
            }
        }
        sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES('','model_adopted',?)")
            .bind(self.seal(
                &json!({"actor":user,"agent_id":agent,"entry_id":source.id,"origin":origin}),
            )?)
            .execute(self.models_pool())
            .await?;
        self.commit_partition(locked, &catalog).await?;
        Ok(result)
    }
}

/// Private admission snapshot. Serializable for encrypted run storage, never an
/// account response; it pins metadata and credential generation without secrets.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlatformPin {
    pub publication_revision: u64,
    pub entry: crate::platform_catalog::Entry,
    pub credential_generation: String,
}
impl<C: crate::storage::RuntimeStorage> crate::storage::Repository<'_, C> {
    pub async fn pin_platform_source(&self, user: &str, source: &Source) -> Result<PlatformPin> {
        let ResolvedSource::Platform {
            publication_revision,
            entry,
        } = self.resolve_account_model_source(user, source).await?
        else {
            bail!("Platform source required");
        };
        let credential_generation = self.platform_credential_generation(&entry).await?;
        Ok(PlatformPin {
            publication_revision,
            entry,
            credential_generation,
        })
    }
    /// Live entitlement and agent relationship are required on every dispatch.
    /// This internal primitive does not itself appoint or authorize a roster row.
    pub async fn platform_dispatch_tokens(
        &self,
        user: &str,
        agent: &str,
        pin: &PlatformPin,
    ) -> Result<Value> {
        let access = self.live_access(user, agent).await?;
        use crate::transport::meter::FACTS;
        let mut tokens = self.platform_call_tokens(user, pin, &access).await?;
        if tokens[FACTS].is_object() {
            tokens[FACTS]["kind"] = json!("decision");
        }
        Ok(tokens)
    }
    /// [`Self::platform_dispatch_tokens`] with the access the caller read just now for this
    /// call: a run reads it with its own chat (a hidden Designer chat lifts its owner), which the
    /// plain agent check cannot see. Refused unless it admits; the account entitlement and the
    /// pin are checked here as well. Runs are recovered and their tools authorized through this
    /// too, so it does not ask the owner's catalog switch ([`Self::platform_call_tokens`]).
    /// A catalog model's key carries who pays for its calls; the caller adds what the call is for.
    pub(crate) async fn platform_tokens_with_access(
        &self,
        user: &str,
        pin: &PlatformPin,
        access: &webagent_access::authority::LiveAccess,
    ) -> Result<Value> {
        if !access.admitted() {
            bail!("Agent access revoked");
        }
        self.published_entry(user, pin).await?;
        self.pinned_tokens(user, pin, access).await
    }
    /// [`Self::platform_tokens_with_access`] for a caller that starts a model call now: the
    /// payer's catalog switch is asked, for the entry as it is published now and not as the run
    /// pinned it, so a model closed since then is refused too.
    pub(crate) async fn platform_call_tokens(
        &self,
        user: &str,
        pin: &PlatformPin,
        access: &webagent_access::authority::LiveAccess,
    ) -> Result<Value> {
        if !access.admitted() {
            bail!("Agent access revoked");
        }
        let entry = self.published_entry(user, pin).await;
        // A model that is gone is no reason to hide that the payer may use none.
        let asked = entry.as_ref().unwrap_or(&pin.entry);
        if let Some(blocked) = CatalogBlocked::of_entry(access, asked) {
            return Err(blocked.error());
        }
        entry?;
        self.pinned_tokens(user, pin, access).await
    }
    /// The entry behind `pin` as it is published now, which must still run on the same service.
    async fn published_entry(
        &self,
        user: &str,
        pin: &PlatformPin,
    ) -> Result<crate::platform_catalog::Entry> {
        let source = Source {
            origin: Origin::Platform,
            entry_id: platform_id(&pin.entry.id),
        };
        let ResolvedSource::Platform { entry, .. } =
            self.resolve_account_model_source(user, &source).await?
        else {
            bail!("Platform source required");
        };
        if entry.transport != pin.entry.transport {
            bail!("Platform transport changed");
        }
        Ok(entry)
    }
    /// The credential `pin` was made with and, for a catalog model, who pays.
    async fn pinned_tokens(
        &self,
        user: &str,
        pin: &PlatformPin,
        access: &webagent_access::authority::LiveAccess,
    ) -> Result<Value> {
        // Rename or publication alone cannot reroute the accepted upstream model.
        let mut tokens = self
            .platform_tokens_pinned(&pin.entry, &pin.credential_generation)
            .await?;
        if covers(&pin.entry.transport) {
            tokens[crate::transport::meter::FACTS] = json!({"owner":access.payer_id,"agent":access.agent_id,
                "requester":user,"entry_id":pin.entry.id,"model":pin.entry.upstream_model,
                "billable":access.owner_catalog.billable});
        }
        Ok(tokens)
    }
}
/// The entry and connection an adopted platform entry gets in the agent catalog.
fn adopted_records(
    entry: crate::platform_catalog::Entry,
) -> (
    crate::model_selection::ModelEntry,
    crate::model_selection::Connection,
) {
    let id = platform_id(&entry.id);
    let bridge_clients = entry.bridge_client.into_iter().collect();
    let bridge_route = entry.bridge_route;
    (
        crate::model_selection::ModelEntry {
            id: id.clone(),
            owner_id: "platform_catalog".into(),
            connection_id: id.clone(),
            upstream_model: entry.upstream_model,
            display_name: entry.display_name,
            capabilities: entry.capabilities,
            allowed_agents: BTreeSet::new(),
            bridge_clients,
            bridge_route,
            auto_resume_on_usage_reset: entry.auto_resume_on_usage_reset,
            revision: 1,
        },
        crate::model_selection::Connection {
            id: id.clone(),
            owner_id: "platform_catalog".into(),
            transport: entry.transport,
            credential_ref: format!("platform_key:{}", entry.id),
            allowed_agents: BTreeSet::new(),
            revision: 1,
            revoked: false,
        },
    )
}

impl<C: crate::storage::RuntimeStorage> crate::storage::Repository<'_, C> {
    /// Published local models are offered to every agent with no adoption step: add each one
    /// `agent` does not have yet to `catalog`, as an adopted platform entry would look, for the
    /// agent's Models page and its roster save. Nothing is stored here; a saved roster that
    /// uses one keeps it (see [`drop_local_sources`]).
    pub async fn with_local_sources(
        &self,
        user: &str,
        agent: &str,
        catalog: &mut crate::model_selection::Catalog,
    ) -> Result<()> {
        let Some(snapshot) = self
            .platform_roster()
            .await?
            .and_then(|roster| roster.published().cloned())
        else {
            return Ok(());
        };
        let local = crate::model_selection::Transport::Local;
        for entry in snapshot
            .entries
            .into_values()
            .filter(|e| e.transport == local)
        {
            let id = platform_id(&entry.id);
            if catalog
                .entries
                .get(&id)
                .is_some_and(|e| e.allowed_agents.contains(agent))
            {
                continue;
            }
            let source = Source {
                origin: Origin::Platform,
                entry_id: id.clone(),
            };
            let Ok(pin) = self.pin_platform_source(user, &source).await else {
                continue;
            };
            let (model, connection) = adopted_records(entry);
            for granted in [
                &mut catalog
                    .entries
                    .entry(id.clone())
                    .or_insert(model)
                    .allowed_agents,
                &mut catalog
                    .connections
                    .entry(id.clone())
                    .or_insert(connection)
                    .allowed_agents,
            ] {
                granted.insert(agent.into());
            }
            catalog.platform_sources.entry(id).or_insert(pin);
        }
        Ok(())
    }
}

/// Whether `roster` uses entry `id`: listed, appointed to a role or mode, or a backup.
pub fn roster_uses(roster: Option<&crate::model_selection::AgentModels>, id: &str) -> bool {
    roster.is_some_and(|r| {
        r.entry_ids.iter().any(|e| e == id)
            || r.roles.values().any(|role| role.entry_id == id)
            || r.mode_models.values().any(|m| m == id)
            || r.aliases
                .iter()
                .any(|(entry, backups)| entry == id || backups.iter().any(|b| b == id))
    })
}

/// Undo [`Repository::with_local_sources`] in `next` for each local entry `keep` rejects, so
/// saving a roster stores only the local models it uses. `stored` is the saved catalog.
pub fn drop_local_sources(
    stored: &crate::model_selection::Catalog,
    next: &mut crate::model_selection::Catalog,
    agent: &str,
    keep: impl Fn(&str) -> bool,
) {
    let added: Vec<String> = next
        .entries
        .iter()
        .filter(|(id, entry)| {
            entry.allowed_agents.contains(agent)
                && stored
                    .entries
                    .get(*id)
                    .is_none_or(|e| !e.allowed_agents.contains(agent))
                && next.platform_sources.contains_key(*id)
        })
        .map(|(id, _)| id.clone())
        .filter(|id| !keep(id))
        .collect();
    for id in added {
        match stored.entries.get(&id) {
            Some(entry) => {
                next.entries.insert(id.clone(), entry.clone());
            }
            None => {
                next.entries.remove(&id);
            }
        }
        match stored.connections.get(&id) {
            Some(connection) => {
                next.connections.insert(id.clone(), connection.clone());
            }
            None => {
                next.connections.remove(&id);
            }
        }
        if !stored.platform_sources.contains_key(&id) {
            next.platform_sources.remove(&id);
        }
    }
}
