//! Role-free platform publication metadata. Credentials deliberately cannot occur in snapshots.
use crate::compaction::{ModelCompaction, ModelSummarizer, ModelWindow};
use crate::model_selection::Transport;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: String,
    pub display_name: String,
    pub upstream_model: String,
    pub transport: Transport,
    pub capabilities: BTreeSet<String>,
    /// The one paired client of the catalog's own bridge link (see
    /// [`Repository::platform_bridge_secret`]) that answers a bridge entry; bridge entries only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_client: Option<String>,
    /// The route of that client that answers (see `ModelEntry::bridge_route`); None = any route
    /// of the entry's provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_route: Option<String>,
    /// Context limits for every agent that adds this model (owner decision 2026-12-12): the
    /// ceiling becomes the model's own limit there, which an agent may only lower, and the
    /// other values fill the agent's blanks (see `ModelWindow::with_catalog`). Who summarizes
    /// stays each agent's choice, so `summarizer` is always the default here.
    #[serde(default, skip_serializing_if = "ModelCompaction::is_blank")]
    pub compaction: ModelCompaction,
    /// Reasoning effort on an agent that sets none for this model; None = the provider's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Other catalog models (catalog ids) a failing call moves to, in order, before the
    /// agent's own aliases; an agent adding this model adds them too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backups: Vec<String>,
    /// Bridge entries only: a run whose last model hit this model's usage limit waits for the
    /// reset and resumes 60 s after it, for every agent using it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_resume_on_usage_reset: bool,
    /// Only agents an administrator pays for may use this model. Never on a "Local" entry, whose
    /// calls nobody pays for.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub administrators_only: bool,
}

impl Entry {
    /// Whether owners pay for this model, so it needs a price: neither one of the installation's
    /// own ("Local"), nor one for administrators only, as a bridge entry always is once billing
    /// charges ([`webagent_access::billing_link::Link::bridges_closed`]).
    #[must_use]
    pub fn sold(&self) -> bool {
        crate::catalog_switch::covers(&self.transport)
            && !self.administrators_only
            && !self.transport.provider_id().is_bridge()
    }
    /// Why owners can't be charged fairly for this model at any price, for one that is open to
    /// them ([`Self::sold`]).
    #[must_use]
    pub fn unsellable(&self) -> Option<&'static str> {
        if !self.sold() {
            None
        } else if self.capabilities.contains("image") {
            Some("it makes images, and there is no price per picture")
        } else if !self.transport.counts_stopped_input() {
            Some(
                "its provider doesn't report the input of a stopped reply, so owners would pay \
                 for an estimate",
            )
        } else {
            None
        }
    }
    /// Why this entry's limits or effort do not fit its model in the live provider file, for
    /// a draft save: the ceiling within the model's own limit, the trigger at or below the
    /// fold point, and an effort the model offers. `app_output_tokens` is the app file's output
    /// reservation, which a blank catalog value falls back to.
    pub fn limits_problem(&self, app_output_tokens: Option<usize>) -> Option<String> {
        let provider = self.transport.provider_id();
        let model = &self.upstream_model;
        let name = &self.display_name;
        if let Some(effort) = &self.effort {
            if crate::providers::supported(provider, model, Some(effort)).is_none() {
                return Some(format!("{name} does not offer the effort {effort}"));
            }
        }
        if self.compaction.is_blank() {
            return None;
        }
        let window = ModelWindow::of(provider, model, name);
        if let (Some(ceiling), Some(full)) =
            (self.compaction.ceiling_tokens, window.full_context_tokens)
        {
            if ceiling > full {
                return Some(format!(
                    "{name}'s ceiling must stay within the model's own limit ({full} tokens)"
                ));
            }
        }
        let window = window.with_catalog(Some(&self.compaction));
        let limits = crate::compaction::limits(
            None,
            &window,
            app_output_tokens,
            &crate::compaction::AgentCompaction::default(),
        )?;
        (limits.trigger_tokens > limits.fold_tokens).then(|| {
            format!(
                "{name}'s summary trigger must stay at or below 98% of its ceiling less its output \
                 reservation ({} tokens)",
                limits.fold_tokens
            )
        })
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Snapshot {
    pub revision: u64,
    pub entries: BTreeMap<String, Entry>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roster {
    pub revision: u64,
    pub draft: BTreeMap<String, Entry>,
    pub published_revision: Option<u64>,
    pub history: Vec<Snapshot>,
}
impl Roster {
    pub fn validate(&self) -> Result<()> {
        if self.revision == 0 || self.draft.len() > 256 || self.history.len() > 256 {
            bail!("Invalid platform roster");
        }
        for entries in std::iter::once(&self.draft).chain(self.history.iter().map(|s| &s.entries)) {
            if entries.len() > 256 {
                bail!("Platform roster exceeds limit");
            }
            for (id, e) in entries {
                if id!=&e.id || !webagent_access::valid_id(id) || e.display_name.trim().is_empty()
                    || e.display_name.len()>200 || !valid_model(&e.upstream_model)
                    // A bridge entry runs on the catalog's own link, never an account's, and names
                    // the one client that answers it.
                    || e.transport.provider_id().is_bridge() != e.bridge_client.is_some()
                    || e.bridge_client.as_deref().is_some_and(|c| !valid_client(c))
                    || e.bridge_route.as_deref().is_some_and(|r| !crate::model_selection::valid_route(r))
                    // Local models answer decision requests only, until a chat route exists.
                    || (e.transport == Transport::Local
                        && e.capabilities != BTreeSet::from(["decision".to_owned()]))
                    || e.capabilities.iter().any(|c|!matches!(c.as_str(),"text"|"decision"|"vision"|"image"|"voice"|"video"))
                    || e.compaction.validate().is_err()
                    || e.compaction.summarizer != ModelSummarizer::default()
                    || e.effort.as_deref().is_some_and(|effort| !valid_effort(effort))
                    // Backups name other models of the same catalog, once each.
                    || e.backups.len() >= crate::model_selection::MAX_CANDIDATES
                    || e.backups.iter().any(|b| b == id || !entries.contains_key(b))
                    || e.backups.iter().collect::<BTreeSet<_>>().len() != e.backups.len()
                    || (e.auto_resume_on_usage_reset && !e.transport.provider_id().is_bridge())
                    || (e.administrators_only && e.transport == Transport::Local)
                {
                    bail!("Invalid platform model metadata");
                }
            }
        }
        let mut revisions = BTreeSet::new();
        if self
            .history
            .iter()
            .any(|s| s.revision == 0 || s.revision > self.revision || !revisions.insert(s.revision))
            || self
                .published_revision
                .is_some_and(|r| !revisions.contains(&r))
        {
            bail!("Invalid platform publication history");
        }
        Ok(())
    }
    pub fn published(&self) -> Option<&Snapshot> {
        self.published_revision
            .and_then(|r| self.history.iter().find(|s| s.revision == r))
    }
    /// Revision fences also cover drafts: rollback always creates a NEW publication.
    pub fn publish(&mut self, expected: u64, rollback: Option<u64>) -> Result<()> {
        if self.revision != expected {
            bail!("Platform roster revision changed");
        }
        if self.history.len() >= 256 {
            bail!("Platform roster cannot publish");
        }
        self.validate()?;
        let entries = match rollback {
            Some(r) => self
                .history
                .iter()
                .find(|s| s.revision == r)
                .ok_or_else(|| anyhow::anyhow!("Publication not found"))?
                .entries
                .clone(),
            None => self.draft.clone(),
        };
        self.revision = self
            .revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
        self.history.push(Snapshot {
            revision: self.revision,
            entries,
        });
        self.published_revision = Some(self.revision);
        self.validate()
    }
}
pub use crate::valid_model;
/// An effort level's name, as provider files spell them (low, high, xhigh, ...).
fn valid_effort(effort: &str) -> bool {
    !effort.is_empty()
        && effort.len() <= 32
        && effort
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}
/// A paired client's id, as pairing mints it (a hyphenated UUID).
fn valid_client(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

#[cfg(test)]
mod tests {
    use super::*;
    fn roster() -> Roster {
        Roster {
            revision: 1,
            draft: BTreeMap::new(),
            published_revision: None,
            history: vec![],
        }
    }
    #[test]
    fn drafts_do_not_publish_and_stale_publish_fails() {
        let mut r = roster();
        assert!(r.published().is_none());
        r.publish(1, None).unwrap();
        assert_eq!(r.published().unwrap().revision, 2);
        assert!(r.publish(1, None).is_err());
    }
    #[test]
    fn rollback_creates_new_revision() {
        let mut r = roster();
        r.publish(1, None).unwrap();
        r.publish(2, Some(2)).unwrap();
        assert_eq!(r.published_revision, Some(3));
        assert_eq!(r.history.len(), 2);
    }
    #[test]
    fn typesafe_decision_only_entry_validates_and_uses_api_key() {
        let transport: Transport = serde_json::from_str("\"typesafe\"").unwrap();
        assert!(transport.uses_api_key());
        let mut roster = roster();
        roster.draft.insert(
            "jev".into(),
            Entry {
                id: "jev".into(),
                display_name: "Jev".into(),
                upstream_model: "jev-latest".into(),
                transport,
                capabilities: BTreeSet::from(["decision".into()]),
                bridge_client: None,
                bridge_route: None,
                compaction: Default::default(),
                effort: None,
                backups: Vec::new(),
                auto_resume_on_usage_reset: false,
                administrators_only: false,
            },
        );
        roster.validate().unwrap();
        assert!(!roster.draft["jev"].capabilities.contains("text"));
    }
    #[test]
    fn local_entries_are_keyless_decision_models_only() {
        assert!(!Transport::Local.uses_api_key());
        let mut roster = roster();
        let entry = |capabilities: &[&str]| Entry {
            id: "laya".into(),
            display_name: "Laya".into(),
            upstream_model: "laya".into(),
            transport: Transport::Local,
            capabilities: capabilities.iter().map(|c| (*c).to_owned()).collect(),
            bridge_client: None,
            bridge_route: None,
            compaction: Default::default(),
            effort: None,
            backups: Vec::new(),
            auto_resume_on_usage_reset: false,
            administrators_only: false,
        };
        roster.draft.insert("laya".into(), entry(&["decision"]));
        roster.validate().unwrap();
        for capabilities in [&["text"][..], &["decision", "text"][..]] {
            roster.draft.insert("laya".into(), entry(capabilities));
            assert!(roster.validate().is_err());
        }
        let mut closed = entry(&["decision"]);
        closed.administrators_only = true;
        roster.draft.insert("laya".into(), closed);
        assert!(roster.validate().is_err(), "nobody pays for a Local model");
    }
    #[test]
    fn bridge_entries_name_exactly_one_catalog_client() {
        let transport: Transport = serde_json::from_str("\"opencode_bridge\"").unwrap();
        let mut roster = roster();
        let entry = |bridge_client: Option<&str>| Entry {
            id: "beam".into(),
            display_name: "Beam".into(),
            upstream_model: "opencode/beam-free".into(),
            transport,
            capabilities: BTreeSet::from(["text".into()]),
            bridge_client: bridge_client.map(str::to_owned),
            bridge_route: None,
            compaction: Default::default(),
            effort: None,
            backups: Vec::new(),
            auto_resume_on_usage_reset: true,
            administrators_only: false,
        };
        roster.draft.insert(
            "beam".into(),
            entry(Some("1b4e28ba-2fa1-11d2-883f-0016d3cca427")),
        );
        roster.validate().unwrap();
        for client in [None, Some(""), Some("../other")] {
            roster.draft.insert("beam".into(), entry(client));
            assert!(roster.validate().is_err());
        }
        // A client on a keyed provider is refused too.
        let mut keyed = entry(Some("client"));
        keyed.transport = Transport::DEEPSEEK;
        roster.draft.insert("beam".into(), keyed);
        assert!(roster.validate().is_err());
    }
    #[test]
    fn secrets_and_roles_are_rejected_and_namespaced_models_validate() {
        assert!(valid_model("organization/model-name"));
        assert!(!valid_model("model\n"));
        assert!(serde_json::from_value::<Entry>(serde_json::json!({"id":"x","display_name":"X","upstream_model":"m","transport":"deepseek","capabilities":["text"],"api_key":"secret"})).is_err());
    }
    #[test]
    fn catalog_limits_fit_the_model_and_leave_summarizing_to_agents() {
        // The provider file is live: the effort is whichever level it offers for the model.
        let offered =
            crate::providers::efforts(crate::provider::ProviderId::DEEPSEEK, "deepseek-flash")
                .unwrap()
                .levels;
        let mut entry = Entry {
            id: "flash".into(),
            display_name: "Flash".into(),
            upstream_model: "deepseek-flash".into(),
            transport: Transport::DEEPSEEK,
            capabilities: BTreeSet::from(["text".into()]),
            bridge_client: None,
            bridge_route: None,
            compaction: ModelCompaction {
                ceiling_tokens: Some(400_000),
                trigger_tokens: Some(200_000),
                ..Default::default()
            },
            effort: offered.first().cloned(),
            backups: Vec::new(),
            auto_resume_on_usage_reset: false,
            administrators_only: false,
        };
        assert_eq!(entry.limits_problem(None), None);
        let mut roster = roster();
        roster.draft.insert("flash".into(), entry.clone());
        roster.validate().unwrap();
        // The ceiling stays within the provider's window, the trigger below the fold point.
        entry.compaction.ceiling_tokens = Some(10_000_000);
        assert!(entry.limits_problem(None).unwrap().contains("own limit"));
        entry.compaction.ceiling_tokens = Some(210_000);
        assert!(entry
            .limits_problem(None)
            .unwrap()
            .contains("summary trigger"));
        entry.compaction.ceiling_tokens = None;
        entry.effort = Some("turbo".into());
        assert!(entry.limits_problem(None).unwrap().contains("effort"));
        // Who summarizes is each agent's own choice.
        entry.effort = None;
        entry.compaction.summarizer = ModelSummarizer::Compaction;
        roster.draft.insert("flash".into(), entry);
        assert!(roster.validate().is_err());
    }
    /// A catalog model's backups name other models of the same catalog, once each, never itself.
    #[test]
    fn catalog_backups_name_other_catalog_models() {
        let mut roster = roster();
        let entry = |id: &str, backups: &[&str]| Entry {
            id: id.into(),
            display_name: id.into(),
            upstream_model: "deepseek-flash".into(),
            transport: Transport::DEEPSEEK,
            capabilities: BTreeSet::from(["text".into()]),
            bridge_client: None,
            bridge_route: None,
            compaction: Default::default(),
            effort: None,
            backups: backups.iter().map(|b| (*b).to_owned()).collect(),
            auto_resume_on_usage_reset: false,
            administrators_only: false,
        };
        roster.draft.insert("one".into(), entry("one", &["two"]));
        roster.draft.insert("two".into(), entry("two", &["one"]));
        roster.validate().unwrap();
        for backups in [&["one"][..], &["missing"][..], &["two", "two"][..]] {
            roster.draft.insert("one".into(), entry("one", backups));
            assert!(roster.validate().is_err());
        }
        // Usage-limit auto-resume is for bridge models only.
        let mut keyed = entry("one", &[]);
        keyed.auto_resume_on_usage_reset = true;
        roster.draft.insert("one".into(), keyed);
        assert!(roster.validate().is_err());
    }
}

// The one app-wide catalog: an application-owned encrypted document, separate from private agent connections.
const KEY: &str = "platform_catalog:v1";
impl<C: crate::storage::RuntimeStorage> crate::storage::Repository<'_, C> {
    pub async fn platform_roster(&self) -> Result<Option<Roster>> {
        use sqlx::Row;
        let row = sqlx::query("SELECT value FROM docs WHERE key=?")
            .bind(KEY)
            .fetch_optional(self.models_pool())
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let roster: Roster = serde_json::from_value(self.unseal(&row.get::<Vec<u8>, _>("value"))?)?;
        roster.validate()?;
        Ok(Some(roster))
    }
    /// Typed lifecycle operations only: clients cannot replace publication history.
    pub async fn mutate_platform_roster(
        &self,
        expected: u64,
        operation: Mutation,
        actor: &str,
    ) -> Result<Roster> {
        use sqlx::Row;
        if !webagent_access::valid_id(actor) {
            bail!("Invalid platform catalog actor");
        }
        let mut tx = self.models_pool().begin().await?;
        // Take SQLite's write reservation even for first creation.
        sqlx::query("UPDATE docs SET value=value WHERE key=?")
            .bind(KEY)
            .execute(&mut *tx)
            .await?;
        let row = sqlx::query("SELECT value FROM docs WHERE key=?")
            .bind(KEY)
            .fetch_optional(&mut *tx)
            .await?;
        let mut roster: Roster = match row {
            Some(row) => serde_json::from_value(self.unseal(&row.get::<Vec<u8>, _>("value"))?)?,
            None => {
                if expected != 0 {
                    bail!("Platform catalog revision changed");
                }
                Roster {
                    revision: 0,
                    draft: BTreeMap::new(),
                    published_revision: None,
                    history: vec![],
                }
            }
        };
        if roster.revision != expected {
            bail!("Platform catalog revision changed");
        }
        let kind = match operation {
            Mutation::Draft { entries } => {
                // A key waiting for Publish was entered for the entry's provider then.
                for (id, before) in &roster.draft {
                    if entries.get(id).map(|entry| entry.transport) == Some(before.transport) {
                        continue;
                    }
                    let key = format!("{CREDENTIAL_PREFIX}{id}");
                    let row = sqlx::query("SELECT value FROM docs WHERE key=?")
                        .bind(&key)
                        .fetch_optional(&mut *tx)
                        .await?;
                    let Some(row) = row else { continue };
                    let mut credential: Credential =
                        serde_json::from_value(self.unseal(&row.get::<Vec<u8>, _>("value"))?)?;
                    if credential.pending.take().is_some() {
                        sqlx::query("UPDATE docs SET value=? WHERE key=?")
                            .bind(self.seal(&serde_json::to_value(&credential)?)?)
                            .bind(&key)
                            .execute(&mut *tx)
                            .await?;
                    }
                }
                roster.draft = entries;
                roster.revision = expected
                    .checked_add(1)
                    .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
                "platform_catalog_draft"
            }
            Mutation::Publish { rollback } => {
                roster.publish(expected, rollback)?;
                // Keys waiting for Publish go live with it; a rollback drops them.
                let published = roster
                    .published()
                    .map(|s| s.entries.clone())
                    .unwrap_or_default();
                let rows = sqlx::query("SELECT key,value FROM docs WHERE key LIKE ?")
                    .bind(format!("{CREDENTIAL_PREFIX}%"))
                    .fetch_all(&mut *tx)
                    .await?;
                for row in rows {
                    let key: String = row.get("key");
                    let mut credential: Credential =
                        serde_json::from_value(self.unseal(&row.get::<Vec<u8>, _>("value"))?)?;
                    let Some(pending) = credential.pending.take() else {
                        continue;
                    };
                    let entry = published.get(&key[CREDENTIAL_PREFIX.len()..]);
                    if let (None, Some(entry)) = (rollback, entry) {
                        credential.previous_generation = Some(std::mem::replace(
                            &mut credential.generation,
                            pending.generation,
                        ));
                        credential.api_key = Some(pending.api_key);
                        credential.host = pending.host;
                        credential.transport = entry.transport;
                    }
                    sqlx::query("UPDATE docs SET value=? WHERE key=?")
                        .bind(self.seal(&serde_json::to_value(&credential)?)?)
                        .bind(&key)
                        .execute(&mut *tx)
                        .await?;
                }
                "platform_catalog_publish"
            }
        };
        roster.validate()?;
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
            .bind(KEY).bind(self.seal(&serde_json::to_value(&roster)?)?).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES('',?,?)")
            .bind(kind)
            .bind(self.seal(&serde_json::json!({"actor":actor,"revision":roster.revision}))?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(roster)
    }
}
pub enum Mutation {
    Draft { entries: BTreeMap<String, Entry> },
    Publish { rollback: Option<u64> },
}

/// The fixed credential generation of keyless local entries.
const LOCAL_GENERATION: &str = "local";
/// The fixed credential generation of bridge entries: their key is the catalog's link secret.
const BRIDGE_GENERATION: &str = "bridge";
/// The catalog's own bridge link secret, one for every bridge provider. Account links live
/// under `harness_bridge_provider:<owner>`, so the two never share clients or calls.
const BRIDGE_LINK: &str = "harness_bridge_platform:link";

/// Where each entry's sealed credential is stored: this prefix plus the entry id.
const CREDENTIAL_PREFIX: &str = "platform_credential:v1:";

/// Private current credential state. Never serialized into publication metadata.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Credential {
    generation: String,
    transport: Transport,
    api_key: Option<String>,
    /// The address `api_key` was entered for (see [`crate::provider::key_host`]); absent for
    /// the address `crate::provider::saved_host` gives without a record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host: Option<String>,
    /// A replacement key for a published entry, served only after the next Publish.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pending: Option<PendingKey>,
    /// The generation the last Publish replaced; pins taken before it keep working.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_generation: Option<String>,
}

/// A key waiting for Publish, with the generation it will take.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PendingKey {
    generation: String,
    api_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    host: Option<String>,
}
impl<C: crate::storage::RuntimeStorage> crate::storage::Repository<'_, C> {
    /// The caller must authorize installation administration. Rotation advances the
    /// catalog fence and mints a generation; clearing retains a tombstone generation. A new
    /// key for a published entry waits as pending (the current key keeps serving) until the
    /// next Publish; the returned generation is then the pending one.
    pub async fn platform_credential_set(
        &self,
        entry_id: &str,
        expected: u64,
        api_key: Option<&str>,
        actor: &str,
    ) -> Result<String> {
        use sqlx::Row;
        if !webagent_access::valid_id(entry_id)
            || !webagent_access::valid_id(actor)
            || api_key.is_some_and(|key| {
                key.is_empty() || key.len() > 4096 || !key.bytes().all(|b| b.is_ascii_graphic())
            })
        {
            bail!("Invalid platform credential input");
        }
        let mut tx = self.models_pool().begin().await?;
        sqlx::query("UPDATE docs SET value=value WHERE key=?")
            .bind(KEY)
            .execute(&mut *tx)
            .await?;
        let row = sqlx::query("SELECT value FROM docs WHERE key=?")
            .bind(KEY)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Catalog not found"))?;
        let mut roster: Roster =
            serde_json::from_value(self.unseal(&row.get::<Vec<u8>, _>("value"))?)?;
        roster.validate()?;
        if roster.revision != expected {
            bail!("Catalog revision changed");
        }
        let entry = roster
            .draft
            .get(entry_id)
            .ok_or_else(|| anyhow::anyhow!("Draft entry not found"))?;
        // Subscription authorization is a separate interactive contract, not an API key.
        if !entry.transport.uses_api_key() {
            bail!("Transport does not accept API keys");
        }
        let host = match api_key {
            // Left out where its absence already means this address: an earlier release can't
            // read a record that has it.
            Some(_) => crate::provider::key_host(entry.transport)?.filter(|host| {
                let unrecorded = serde_json::Value::Null;
                crate::provider::saved_host(&unrecorded, entry.transport) != Some(host.as_str())
            }),
            None => None,
        };
        let generation = uuid::Uuid::new_v4().to_string();
        let credential_key = format!("{CREDENTIAL_PREFIX}{entry_id}");
        let published = roster
            .published()
            .is_some_and(|snapshot| snapshot.entries.contains_key(entry_id));
        let credential = match api_key {
            Some(key) if published => {
                let current = sqlx::query("SELECT value FROM docs WHERE key=?")
                    .bind(&credential_key)
                    .fetch_optional(&mut *tx)
                    .await?;
                let mut credential = match current {
                    Some(row) => {
                        serde_json::from_value(self.unseal(&row.get::<Vec<u8>, _>("value"))?)?
                    }
                    None => Credential {
                        generation: uuid::Uuid::new_v4().to_string(),
                        transport: entry.transport,
                        api_key: None,
                        host: None,
                        pending: None,
                        previous_generation: None,
                    },
                };
                credential.pending = Some(PendingKey {
                    generation: generation.clone(),
                    api_key: key.to_owned(),
                    host,
                });
                credential
            }
            _ => Credential {
                generation: generation.clone(),
                transport: entry.transport,
                api_key: api_key.map(str::to_owned),
                host,
                pending: None,
                previous_generation: None,
            },
        };
        let pending = credential.pending.is_some();
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
            .bind(credential_key).bind(self.seal(&serde_json::to_value(credential)?)?).execute(&mut *tx).await?;
        roster.revision = expected
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
        sqlx::query("UPDATE docs SET value=? WHERE key=?")
            .bind(self.seal(&serde_json::to_value(&roster)?)?)
            .bind(KEY)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES('','platform_credential_changed',?)")
            .bind(self.seal(&serde_json::json!({"actor":actor,"entry_id":entry_id,
                "revision":roster.revision,"configured":api_key.is_some(),"pending":pending}))?)
            .execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(generation)
    }
    /// Drop the key waiting for Publish on `entry_id` (administrators only, checked by the
    /// caller). Advances the catalog fence. `false` when no key was waiting.
    pub async fn platform_pending_clear(
        &self,
        entry_id: &str,
        expected: u64,
        actor: &str,
    ) -> Result<bool> {
        use sqlx::Row;
        if !webagent_access::valid_id(entry_id) || !webagent_access::valid_id(actor) {
            bail!("Invalid platform credential input");
        }
        let mut tx = self.models_pool().begin().await?;
        sqlx::query("UPDATE docs SET value=value WHERE key=?")
            .bind(KEY)
            .execute(&mut *tx)
            .await?;
        let row = sqlx::query("SELECT value FROM docs WHERE key=?")
            .bind(KEY)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| anyhow::anyhow!("Catalog not found"))?;
        let mut roster: Roster =
            serde_json::from_value(self.unseal(&row.get::<Vec<u8>, _>("value"))?)?;
        if roster.revision != expected {
            bail!("Catalog revision changed");
        }
        let credential_key = format!("{CREDENTIAL_PREFIX}{entry_id}");
        let Some(row) = sqlx::query("SELECT value FROM docs WHERE key=?")
            .bind(&credential_key)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(false);
        };
        let mut credential: Credential =
            serde_json::from_value(self.unseal(&row.get::<Vec<u8>, _>("value"))?)?;
        if credential.pending.take().is_none() {
            return Ok(false);
        }
        sqlx::query("UPDATE docs SET value=? WHERE key=?")
            .bind(self.seal(&serde_json::to_value(&credential)?)?)
            .bind(&credential_key)
            .execute(&mut *tx)
            .await?;
        roster.revision = expected
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Revision exhausted"))?;
        sqlx::query("UPDATE docs SET value=? WHERE key=?")
            .bind(self.seal(&serde_json::to_value(&roster)?)?)
            .bind(KEY)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES('','platform_credential_pending_cleared',?)")
            .bind(self.seal(&serde_json::json!({"actor":actor,"entry_id":entry_id,
                "revision":roster.revision}))?)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(true)
    }
    /// The entry ids with a key waiting for Publish (ids only, never keys).
    pub async fn platform_pending_keys(&self) -> Result<Vec<String>> {
        use sqlx::Row;
        let rows = sqlx::query("SELECT key,value FROM docs WHERE key LIKE ?")
            .bind(format!("{CREDENTIAL_PREFIX}%"))
            .fetch_all(self.models_pool())
            .await?;
        let mut ids = Vec::new();
        for row in rows {
            let key: String = row.get("key");
            let credential: Credential =
                serde_json::from_value(self.unseal(&row.get::<Vec<u8>, _>("value"))?)?;
            if credential.pending.is_some() {
                ids.push(key[CREDENTIAL_PREFIX.len()..].to_owned());
            }
        }
        Ok(ids)
    }
    /// Internal admission metadata only. The generation invalidates accepted plans
    /// on rotation; neither this result nor publication history includes the key.
    pub async fn platform_credential_generation(&self, entry: &Entry) -> Result<String> {
        use sqlx::Row;
        if !webagent_access::valid_id(&entry.id) {
            bail!("Invalid credential identity");
        }
        // Local models need no key: the host relay holds theirs.
        if entry.transport == Transport::Local {
            return Ok(LOCAL_GENERATION.to_owned());
        }
        if entry.transport.provider_id().is_bridge() {
            return Ok(BRIDGE_GENERATION.to_owned());
        }
        let row = sqlx::query("SELECT value FROM docs WHERE key=?")
            .bind(format!("platform_credential:v1:{}", entry.id))
            .fetch_optional(self.models_pool())
            .await?
            .ok_or_else(|| anyhow::anyhow!("Platform credential unavailable"))?;
        let credential: Credential =
            serde_json::from_value(self.unseal(&row.get::<Vec<u8>, _>("value"))?)?;
        if credential.transport != entry.transport || credential.api_key.is_none() {
            bail!("Platform credential unavailable");
        }
        Ok(credential.generation)
    }
    /// Dispatch-only resolution: an older generation must never pick up a rotated
    /// secret. Return the provider's internal token shape, not a browser response.
    pub async fn platform_tokens_pinned(
        &self,
        entry: &Entry,
        generation: &str,
    ) -> Result<serde_json::Value> {
        use sqlx::Row;
        if !webagent_access::valid_id(&entry.id) {
            bail!("Invalid credential identity");
        }
        if entry.transport == Transport::Local {
            if generation != LOCAL_GENERATION {
                bail!("Pinned credential revoked or replaced");
            }
            return Ok(serde_json::json!({}));
        }
        // No owner mark: catalog calls go only to clients running the harness in the sandbox.
        if entry.transport.provider_id().is_bridge() {
            let secret = match generation == BRIDGE_GENERATION {
                true => self.platform_bridge_secret(false).await?,
                false => None,
            };
            let secret =
                secret.ok_or_else(|| anyhow::anyhow!("Pinned credential revoked or replaced"))?;
            return Ok(
                serde_json::json!({"api_key":secret,"bridge_clients":entry.bridge_client.iter().collect::<Vec<_>>(),"bridge_route":entry.bridge_route}),
            );
        }
        let row = sqlx::query("SELECT value FROM docs WHERE key=?")
            .bind(format!("platform_credential:v1:{}", entry.id))
            .fetch_optional(self.models_pool())
            .await?
            .ok_or_else(|| anyhow::anyhow!("Platform credential unavailable"))?;
        let credential: Credential =
            serde_json::from_value(self.unseal(&row.get::<Vec<u8>, _>("value"))?)?;
        let pinned = credential.generation == generation
            || credential.previous_generation.as_deref() == Some(generation);
        if !pinned || credential.transport != entry.transport {
            bail!("Pinned credential revoked or replaced");
        }
        let key = credential
            .api_key
            .ok_or_else(|| anyhow::anyhow!("Platform credential unavailable"))?;
        let mut tokens = serde_json::json!({"api_key":key});
        if let Some(host) = credential.host {
            tokens["host"] = serde_json::json!(host);
        }
        Ok(tokens)
    }
    /// Safe status only. A metadata transport edit cannot reuse an incompatible key, and a key
    /// entered for another address than the provider's present one has to be entered again.
    pub async fn platform_credential_configured(&self, entry: &Entry) -> Result<bool> {
        use sqlx::Row;
        if !webagent_access::valid_id(&entry.id) {
            bail!("Invalid credential identity");
        }
        if entry.transport == Transport::Local || entry.transport.provider_id().is_bridge() {
            return Ok(true);
        }
        let row = sqlx::query("SELECT value FROM docs WHERE key=?")
            .bind(format!("platform_credential:v1:{}", entry.id))
            .fetch_optional(self.models_pool())
            .await?;
        let Some(row) = row else { return Ok(false) };
        let credential: Credential =
            serde_json::from_value(self.unseal(&row.get::<Vec<u8>, _>("value"))?)?;
        let saved = serde_json::json!({"host":credential.host});
        let same_host = crate::provider::key_host(entry.transport).is_ok_and(|host| {
            host.as_deref() == crate::provider::saved_host(&saved, entry.transport)
        });
        Ok(credential.transport == entry.transport && credential.api_key.is_some() && same_host)
    }
}
impl<C: crate::storage::RuntimeStorage> crate::storage::Repository<'_, C> {
    /// The catalog's own link secret (all bridge providers), made on first use when `create`
    /// (the caller holds `app.gate`). Only administrators pair clients with it, from the catalog.
    pub async fn platform_bridge_secret(&self, create: bool) -> Result<Option<String>> {
        let key = BRIDGE_LINK;
        if let Some(secret) = self
            .catalog_get(key)
            .await?
            .and_then(|v| v["secret"].as_str().map(str::to_owned))
        {
            return Ok(Some(secret));
        }
        if !create {
            return Ok(None);
        }
        let secret = format!(
            "hbl_{}{}",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        self.catalog_put(key, &serde_json::json!({"secret":secret}))
            .await?;
        Ok(Some(secret))
    }
}
