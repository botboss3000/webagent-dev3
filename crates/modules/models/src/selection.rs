//! Model selection records and immutable run plans. No secrets belong in these records.
//! The caller must persist the plan at admission and recheck live grants/revocation
//! before EVERY dispatch. Catalog edits cannot mutate an accepted plan.
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_CANDIDATES: usize = 8;

/// The start of the refusal for a model added to a roster without its grants (#435).
pub const NOT_AUTHORIZED: &str = "New roster entry is not authorized";
/// Start of a catalog write's refusal for a newly appointed role model (#435 audit).
pub const ROLE_NOT_AUTHORIZED: &str = "Role appointment is not authorized";

/// Why an agent may not newly use a catalog model (#435): the one check both the catalog
/// write and the draft check make, so Publish never refuses what the draft did not name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantFailure {
    Missing,
    ModelNotGranted,
    ConnectionNotGranted,
    ConnectionRevoked,
    LacksCapability,
}

impl GrantFailure {
    /// The fixed write refusal after its prefix: names the check, holds no ids or names.
    #[must_use]
    pub const fn refusal(self) -> &'static str {
        match self {
            Self::Missing => "the model is not in the catalog",
            Self::ModelNotGranted => "the model is not granted to the agent",
            Self::ConnectionNotGranted => "the model's connection is not granted to the agent",
            Self::ConnectionRevoked => "the model's connection is revoked",
            Self::LacksCapability => "the model lacks the role's capability",
        }
    }

    /// The draft check's text, with a step an ordinary owner can take.
    #[must_use]
    pub const fn problem(self) -> &'static str {
        match self {
            Self::Missing => "This model is not in the catalog this agent can use",
            Self::ModelNotGranted => {
                "This model is not granted to this agent: add it from My models on this agent's \
                 Model page"
            }
            Self::ConnectionNotGranted => {
                "This model's connection is not granted to this agent: add the model from My \
                 models on this agent's Model page"
            }
            Self::ConnectionRevoked => {
                "This model's connection is revoked: choose another model or restore the connection"
            }
            Self::LacksCapability => "This model cannot serve this role: choose another model",
        }
    }
}

/// The first grant check `agent` fails for catalog model `entry_id` (and `role`'s capability,
/// when given); `None` when it may use it.
#[must_use]
pub fn grant_failure(
    catalog: &Catalog,
    agent: &str,
    entry_id: &str,
    role: Option<ModelRole>,
) -> Option<GrantFailure> {
    let Some(entry) = catalog.entries.get(entry_id) else {
        return Some(GrantFailure::Missing);
    };
    let connection = catalog.connections.get(&entry.connection_id);
    if !entry.allowed_agents.contains(agent) {
        Some(GrantFailure::ModelNotGranted)
    } else if connection.is_none_or(|c| !c.allowed_agents.contains(agent)) {
        Some(GrantFailure::ConnectionNotGranted)
    } else if connection.is_some_and(|c| c.revoked) {
        Some(GrantFailure::ConnectionRevoked)
    } else if role.is_some_and(|role| !role.supported_by(entry)) {
        Some(GrantFailure::LacksCapability)
    } else {
        None
    }
}

/// The fixed refusals a catalog write gives for a request it cannot accept. They name the
/// failed check and hold no ids, names or values, so [`refusal_reason`] may show them.
const FIXED_REFUSALS: [&str; 9] = [
    NOT_AUTHORIZED,
    ROLE_NOT_AUTHORIZED,
    // `validate`, before the grant checks: a role model off the roster or without the role's
    // capability (#435 review).
    "Role entry is outside roster or lacks required capability",
    "Model catalog revision changed",
    "Model record ownership or revision changed",
    "New model record revision must be one",
    "Model record revision exhausted",
    "Model catalog revision exhausted",
    "Guard model required",
];

/// The text of a catalog write's refusal when it is one of the fixed ones (a role's
/// "<Role> model required" included); `None` for anything else, such as a storage error.
#[must_use]
pub fn refusal_reason(error: &anyhow::Error) -> Option<String> {
    let text = error.to_string();
    let fixed = FIXED_REFUSALS.iter().any(|start| text.starts_with(start))
        // `resolve_role`'s "<Role label> model required": a fixed label, never a name.
        || (text.ends_with(" model required")
            && text.len() <= 40
            && !text.chars().any(|c| c.is_ascii_digit()));
    fixed.then_some(text)
}

/// One atomic catalog snapshot. Credentials are stored separately in encrypted docs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub revision: u64,
    #[serde(default)]
    pub platform_sources: BTreeMap<String, crate::account_catalog::PlatformPin>,
    pub connections: BTreeMap<String, Connection>,
    pub entries: BTreeMap<String, ModelEntry>,
    /// Retired backup groups and per-agent assignments; saved catalogs may still hold them.
    #[serde(default, rename = "groups", skip_serializing)]
    pub retired_groups: Retired,
    #[serde(default, rename = "assignments", skip_serializing)]
    pub retired_assignments: Retired,
    #[serde(default)]
    pub agent_models: BTreeMap<String, AgentModels>,
    /// The owner whose partition this is (`agent_rosters`); set by the scoped reads, never
    /// stored or accepted from a client.
    #[serde(skip)]
    pub owner_id: String,
}

impl Catalog {
    pub fn validate(&self) -> Result<()> {
        if self.connections.len() > 256
            || self.entries.len() > 1024
            || self.agent_models.len() > 1024
        {
            bail!("Model catalog exceeds record limits");
        }
        for (id, pin) in &self.platform_sources {
            if !self.entries.contains_key(id)
                || id != &crate::account_catalog::platform_id(&pin.entry.id)
            {
                bail!("Invalid platform provenance");
            }
        }
        for (id, c) in &self.connections {
            if id != &c.id
                || !valid_id(id)
                || !valid_id(&c.owner_id)
                || !valid_id(&c.credential_ref)
                || c.revision == 0
                || c.allowed_agents.iter().any(|id| !valid_id(id))
            {
                bail!("Invalid connection record");
            }
        }
        for (id, e) in &self.entries {
            if id != &e.id
                || !valid_id(id)
                || !valid_id(&e.owner_id)
                || !crate::platform_catalog::valid_model(&e.upstream_model)
                || e.display_name.trim().is_empty()
                || e.display_name.len() > 200
                || e.revision == 0
                || e.allowed_agents.iter().any(|id| !valid_id(id))
                || e.bridge_clients.len() > 16
                || e.bridge_clients.iter().any(|id| !valid_id(id))
                || e.bridge_route.as_deref().is_some_and(|r| !valid_route(r))
                || !self.connections.contains_key(&e.connection_id)
            {
                bail!("Invalid model entry record");
            }
        }
        for (id, roster) in &self.agent_models {
            if id != &roster.agent_id
                || !valid_id(id)
                || !valid_id(&roster.owner_id)
                || roster.revision == 0
                || roster.entry_ids.len() > 256
                || roster.entry_ids.iter().collect::<BTreeSet<_>>().len() != roster.entry_ids.len()
                || roster
                    .entry_ids
                    .iter()
                    .any(|id| !self.entries.contains_key(id))
            {
                bail!("Invalid agent model roster");
            }
            // Model-specific support is checked at use against the live provider file,
            // so editing that file never invalidates a saved roster.
            for (id, effort) in &roster.efforts {
                if !roster.entry_ids.contains(id)
                    || !crate::providers::EFFORTS.contains(&effort.as_str())
                {
                    bail!("Invalid default effort for the agent roster");
                }
            }
            for (id, row) in &roster.compaction {
                if !roster.entry_ids.contains(id) || row.validate().is_err() {
                    bail!("Invalid model compaction limits for the agent roster");
                }
            }
            for (role, appointment) in &roster.roles {
                if appointment.is_none() && role.may_be_none() {
                    continue;
                }
                let entry = self
                    .entries
                    .get(&appointment.entry_id)
                    .ok_or_else(|| anyhow::anyhow!("Role entry missing"))?;
                if !roster.entry_ids.contains(&appointment.entry_id) || !role.supported_by(entry) {
                    bail!("Role entry is outside roster or lacks required capability");
                }
            }
            roster.validate_aliases()?;
            for (mode, id) in &roster.mode_models {
                let text = self
                    .entries
                    .get(id)
                    .is_some_and(|entry| ModelRole::Standard.supported_by(entry));
                if !valid_id(mode) || !roster.entry_ids.contains(id) || !text {
                    bail!("Invalid execution mode model");
                }
            }
        }
        Ok(())
    }

    /// A slot's own appointment, else the first of its defaults ([`ModelRole::defaults`])
    /// whose model has the slot's capability. No usable appointment is an error.
    pub fn resolve_role(&self, agent_id: &str, role: ModelRole) -> Result<SelectionPlan> {
        let roster = self
            .agent_models
            .get(agent_id)
            .ok_or_else(|| anyhow::anyhow!("{} model required", role.label()))?;
        let appointment = roster
            .roles
            .get(&role)
            .or_else(|| {
                role.defaults().iter().find_map(|default| {
                    roster.roles.get(default).filter(|default| {
                        self.entries
                            .get(&default.entry_id)
                            .is_some_and(|entry| role.supported_by(entry))
                    })
                })
            })
            .ok_or_else(|| anyhow::anyhow!("{} model required", role.label()))?;
        self.resolve_use(roster, role, &appointment.entry_id, None)
    }

    /// [`Self::resolve_roster`] with the stand-ins of a catalog model ([`Self::stand_ins`]).
    fn resolve_use(
        &self,
        roster: &AgentModels,
        role: ModelRole,
        entry_id: &str,
        custom_entry_id: Option<String>,
    ) -> Result<SelectionPlan> {
        let mut plan = self.resolve_roster(roster, role, entry_id, custom_entry_id)?;
        if plan.candidates[0].catalog_model() {
            plan.stand_ins = self.stand_ins(roster, role);
        }
        Ok(plan)
    }

    /// What answers for `role` while the owner's catalog switch refuses its model and backups:
    /// the role's own appointment, then its defaults ([`ModelRole::defaults`]), each with its
    /// backups, then any other model on the agent's list that can do the job, so a model the
    /// owner just connected works before it is appointed. Never a catalog model.
    fn stand_ins(&self, roster: &AgentModels, role: ModelRole) -> Vec<Candidate> {
        let appointed = std::iter::once(&role)
            .chain(role.defaults())
            .filter_map(|role| roster.roles.get(role))
            .map(|appointment| &appointment.entry_id);
        let mut found: Vec<Candidate> = Vec::new();
        for id in appointed.chain(&roster.entry_ids) {
            let Ok(plan) = self.resolve_roster(roster, role, id, None) else {
                continue;
            };
            for candidate in plan.candidates {
                if !candidate.catalog_model()
                    && !found.iter().any(|c| c.entry_id == candidate.entry_id)
                {
                    found.push(candidate);
                }
            }
        }
        found.truncate(MAX_CANDIDATES);
        found
    }

    /// The critical tool guard's models in the order it tries them, each as a one-model plan:
    /// the agent's guard model (else its Decision default) and that model's aliases (an alias
    /// may be a decision or a text model), then its System default (else, for an agent that has
    /// none yet, its Modes default) and that model's aliases. A model this agent cannot use is
    /// skipped; no usable model is an error.
    pub fn resolve_guard(&self, agent_id: &str) -> Result<Vec<SelectionPlan>> {
        let roster = self
            .agent_models
            .get(agent_id)
            .ok_or_else(|| anyhow::anyhow!("Guard model required"))?;
        let decision = roster
            .roles
            .get(&ModelRole::Decision)
            .or_else(|| roster.roles.get(&ModelRole::DecisionDefault));
        let text = roster
            .roles
            .get(&ModelRole::SystemDefault)
            .or_else(|| roster.roles.get(&ModelRole::Standard));
        if decision.is_none() && text.is_none() {
            bail!("Guard model required");
        }
        let mut plans = Vec::new();
        let mut seen = BTreeSet::new();
        for (role, appointment) in [(ModelRole::Decision, decision), (ModelRole::Standard, text)] {
            let Some(appointment) = appointment else {
                continue;
            };
            let aliases = roster
                .aliases
                .get(&appointment.entry_id)
                .map_or(&[][..], Vec::as_slice);
            for id in std::iter::once(&appointment.entry_id).chain(aliases) {
                let decision = self
                    .entries
                    .get(id)
                    .is_some_and(|entry| ModelRole::Decision.supported_by(entry));
                let role = match role {
                    ModelRole::Decision if !decision => ModelRole::Standard,
                    role => role,
                };
                if !seen.insert(id) {
                    continue;
                }
                if let Ok(mut plan) = self.resolve_roster(roster, role, id, None) {
                    plan.candidates.truncate(1);
                    plans.push(plan);
                }
            }
        }
        if plans.is_empty() {
            bail!("No usable guard model");
        }
        Ok(plans)
    }

    /// One roster entry of `agent_id` as the critical tool guard would ask it, for an
    /// administrator's guard probe: a decision model as Decision, any other as a text model.
    pub fn resolve_guard_entry(&self, agent_id: &str, entry_id: &str) -> Result<SelectionPlan> {
        let roster = self
            .agent_models
            .get(agent_id)
            .ok_or_else(|| anyhow::anyhow!("Agent model roster required"))?;
        let decision = self
            .entries
            .get(entry_id)
            .is_some_and(|entry| ModelRole::Decision.supported_by(entry));
        let role = if decision {
            ModelRole::Decision
        } else {
            ModelRole::Standard
        };
        let mut plan = self.resolve_roster(roster, role, entry_id, None)?;
        plan.candidates.truncate(1);
        Ok(plan)
    }

    /// The text model for a chat in execution mode `mode`: the mode's own model when the
    /// roster names one, else the Standard (Text) appointment.
    pub fn resolve_mode(&self, agent_id: &str, mode: Option<&str>) -> Result<SelectionPlan> {
        let roster = self.agent_models.get(agent_id);
        match mode.and_then(|mode| roster?.mode_models.get(mode)) {
            Some(entry_id) => {
                self.resolve_use(roster.unwrap(), ModelRole::Standard, entry_id, None)
            }
            None => self.resolve_role(agent_id, ModelRole::Standard),
        }
    }

    /// Custom chat uses an explicit roster entry, with that entry's aliases, and never changes Standard.
    pub fn resolve_custom(&self, agent_id: &str, entry_id: &str) -> Result<SelectionPlan> {
        let roster = self
            .agent_models
            .get(agent_id)
            .ok_or_else(|| anyhow::anyhow!("Agent model roster required"))?;
        self.resolve_use(roster, ModelRole::Standard, entry_id, Some(entry_id.into()))
    }

    /// The selected entry first, then its aliases in the roster's order. The selected entry must
    /// be usable; an alias that lacks the role's capability or authorization is skipped.
    fn resolve_roster(
        &self,
        roster: &AgentModels,
        role: ModelRole,
        entry_id: &str,
        custom_entry_id: Option<String>,
    ) -> Result<SelectionPlan> {
        if !valid_id(&roster.agent_id) || !valid_id(&roster.owner_id) || roster.revision == 0 {
            bail!("Invalid agent model roster");
        }
        let order = self.backup_order(roster, entry_id);
        let mut candidates = Vec::new();
        for (index, id) in order.iter().map(String::as_str).enumerate() {
            let usable = self.usable(roster, role, id);
            let (entry, connection) = match (usable, index) {
                (Ok(found), _) => found,
                (Err(error), 0) => return Err(error),
                (Err(_), _) => continue,
            };
            candidates.push(Candidate {
                retired_limits: Retired,
                default_effort: roster.efforts.get(id).cloned(),
                platform: self.platform_sources.get(id).cloned(),
                entry_id: id.to_owned(),
                entry_revision: entry.revision,
                connection_id: connection.id.clone(),
                connection_revision: connection.revision,
                connection_owner_id: connection.owner_id.clone(),
                credential_ref: connection.credential_ref.clone(),
                transport: connection.transport.clone(),
                upstream_model: entry.upstream_model.clone(),
                vision: entry.capabilities.contains("vision"),
                bridge_clients: entry.bridge_clients.clone(),
                bridge_route: entry.bridge_route.clone(),
                // A catalog model follows the catalog's value, an own model its entry's.
                auto_resume_on_usage_reset: self
                    .platform_sources
                    .get(id)
                    .map_or(entry.auto_resume_on_usage_reset, |pin| {
                        pin.entry.auto_resume_on_usage_reset
                    }),
            });
        }
        Ok(SelectionPlan {
            version: 2,
            retired_revisions: Retired,
            retired_group_revision: Retired,
            agent_id: roster.agent_id.clone(),
            owner_id: roster.owner_id.clone(),
            candidates,
            role,
            custom_entry_id,
            roster_revision: roster.revision,
            catalog_revision: self.revision,
            backup_policy: None,
            stand_ins: Vec::new(),
        })
    }

    /// The order a failing call tries models in: the entry, then its catalog backups (each
    /// followed by its own), then the agent's aliases for it, each followed by its catalog
    /// backups. A model already listed is skipped, and the list stops at `MAX_CANDIDATES`.
    fn backup_order(&self, roster: &AgentModels, entry_id: &str) -> Vec<String> {
        fn add(catalog: &Catalog, id: &str, order: &mut Vec<String>) {
            if order.len() >= MAX_CANDIDATES || order.iter().any(|seen| seen == id) {
                return;
            }
            order.push(id.to_owned());
            if let Some(pin) = catalog.platform_sources.get(id) {
                for backup in &pin.entry.backups {
                    add(catalog, &crate::account_catalog::platform_id(backup), order);
                }
            }
        }
        let mut order = Vec::new();
        add(self, entry_id, &mut order);
        for alias in roster.aliases.get(entry_id).into_iter().flatten() {
            add(self, alias, &mut order);
        }
        order
    }

    /// The roster entry `id` and its connection, when this agent may use them for `role`.
    fn usable(
        &self,
        roster: &AgentModels,
        role: ModelRole,
        id: &str,
    ) -> Result<(&ModelEntry, &Connection)> {
        if !roster.entry_ids.iter().any(|entry| entry == id) {
            bail!("Selected model is outside agent roster");
        }
        let entry = self
            .entries
            .get(id)
            .ok_or_else(|| anyhow::anyhow!("Role entry missing"))?;
        let connection = self
            .connections
            .get(&entry.connection_id)
            .ok_or_else(|| anyhow::anyhow!("Model connection missing"))?;
        if !role.supported_by(entry)
            || entry.id != id
            || connection.id != entry.connection_id
            || entry.revision == 0
            || connection.revision == 0
            || connection.revoked
            || !entry.allowed_agents.contains(&roster.agent_id)
            || !connection.allowed_agents.contains(&roster.agent_id)
        {
            bail!("Role model is incompatible or not authorized");
        }
        Ok((entry, connection))
    }

    pub fn resolve(&self, agent_id: &str) -> Result<SelectionPlan> {
        self.resolve_role(agent_id, ModelRole::Standard)
    }
}

impl<C: crate::storage::RuntimeStorage> crate::storage::Repository<'_, C> {
    /// Save `catalog` as its owner's partition (`catalog.owner_id`, set by the scoped reads).
    pub async fn save_model_catalog(
        &self,
        catalog: &Catalog,
        expected_revision: u64,
    ) -> Result<Catalog> {
        if catalog.owner_id.is_empty() {
            bail!("Model catalog owner required");
        }
        self.save_owner_catalog(&catalog.owner_id.clone(), catalog, expected_revision)
            .await
    }
    /// Save `owner`'s partition and the rosters `catalog` carries, optimistic on the partition
    /// revision. The API must authorize the caller first; storage still refuses every record
    /// and roster that is not `owner`'s (see `agent_rosters::check_owner`).
    /// Takes the partition's write lock BEFORE reading the revision, including first insert.
    pub async fn save_owner_catalog(
        &self,
        owner: &str,
        catalog: &Catalog,
        expected_revision: u64,
    ) -> Result<Catalog> {
        // Removing a model from a roster also removes it from that roster's aliases.
        let mut catalog = catalog.clone();
        catalog.owner_id = owner.to_owned();
        for roster in catalog.agent_models.values_mut() {
            roster.prune_references();
        }
        let catalog = &catalog;
        catalog.validate()?;
        let locked = self
            .lock_partition(owner, Some(catalog.agent_models.keys().cloned().collect()))
            .await?;
        let previous = locked.previous.clone();
        if previous.revision != expected_revision || catalog.revision != expected_revision {
            bail!("Model catalog revision changed");
        }
        let mut saved = catalog.clone();
        // Clients submit the last observed record revision. The server advances it.
        macro_rules! revisions {
            ($field:ident) => {
                for (id, record) in &mut saved.$field {
                    if let Some(old) = previous.$field.get(id) {
                        if record.owner_id != old.owner_id || record.revision != old.revision {
                            bail!("Model record ownership or revision changed");
                        }
                        if record != old {
                            record.revision = old.revision.checked_add(1).ok_or_else(|| {
                                anyhow::anyhow!("Model record revision exhausted")
                            })?;
                        }
                    } else if record.revision != 1 {
                        bail!("New model record revision must be one");
                    }
                }
            };
        }
        revisions!(connections);
        revisions!(entries);
        revisions!(agent_models);
        // Catalog writes authorize newly appointed uses while allowing grants to be
        // revoked from existing appointments. Dispatch checks that live revocation.
        for (id, roster) in &saved.agent_models {
            let previous_roster = previous.agent_models.get(id);
            for entry_id in &roster.entry_ids {
                if previous_roster.is_none_or(|old| !old.entry_ids.contains(entry_id)) {
                    // Fixed texts naming the failed check (#435); no ids or names.
                    if let Some(failure) = grant_failure(&saved, id, entry_id, None) {
                        bail!("{NOT_AUTHORIZED}: {}", failure.refusal());
                    }
                }
            }
            for (role, appointment) in &roster.roles {
                if !appointment.is_none()
                    && previous_roster.and_then(|old| old.roles.get(role)) != Some(appointment)
                {
                    // A changed appointment is a new use even of a model already on the roster.
                    if let Some(failure) =
                        grant_failure(&saved, id, &appointment.entry_id, Some(*role))
                    {
                        bail!("{ROLE_NOT_AUTHORIZED}: {}", failure.refusal());
                    }
                    saved.resolve_role(id, *role)?;
                }
            }
        }
        saved.revision = expected_revision
            .checked_add(1)
            .ok_or_else(|| anyhow::anyhow!("Model catalog revision exhausted"))?;
        self.commit_partition(locked, &saved).await?;
        // A deleted, revoked, re-keyed or re-routed connection clears its models' health.
        for (id, old) in &previous.connections {
            let reset = saved.connections.get(id).is_none_or(|new| {
                new.revoked != old.revoked
                    || new.credential_ref != old.credential_ref
                    || new.transport != old.transport
                    || new.owner_id != old.owner_id
            });
            if reset {
                let reason = match saved.connections.get(id) {
                    None => "deleted",
                    Some(new) if new.revoked && !old.revoked => "revoked",
                    Some(_) => "changed",
                };
                self.close_connection_health_notices(id, reason, crate::health::now())
                    .await?;
                self.clear_connection_health(id).await?;
            }
        }
        Ok(saved)
    }

    /// Takes a deleted agent out of its owner's partition: its roster record (roles and models)
    /// and its grants on model entries and connections, as one partition revision. Only agent
    /// deletion calls this, after the agent owner was authorized. Returns the saved partition,
    /// or `None` when nothing named the agent (no write, no new revision).
    pub async fn remove_agent_from_catalog(&self, agent: &str) -> Result<Option<Catalog>> {
        // An agent already gone from the directory has nothing left in any partition.
        let found: Option<String> =
            sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
                .bind(agent)
                .fetch_optional(self.app_pool)
                .await?;
        let Some(owner) = found else {
            return Ok(None);
        };
        let locked = self
            .lock_partition(&owner, Some([agent.to_owned()].into()))
            .await?;
        let mut saved = locked.previous.clone();
        let mut changed = saved.agent_models.remove(agent).is_some();
        let bump = |revision: &mut u64| -> Result<()> {
            *revision = revision
                .checked_add(1)
                .ok_or_else(|| anyhow::anyhow!("Model record revision exhausted"))?;
            Ok(())
        };
        for connection in saved.connections.values_mut() {
            if connection.allowed_agents.remove(agent) {
                bump(&mut connection.revision)?;
                changed = true;
            }
        }
        for entry in saved.entries.values_mut() {
            if entry.allowed_agents.remove(agent) {
                bump(&mut entry.revision)?;
                changed = true;
            }
        }
        if !changed {
            return Ok(None);
        }
        saved.validate()?;
        bump(&mut saved.revision)?;
        self.commit_partition(locked, &saved).await?;
        Ok(Some(saved))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    OpenaiSubscription,
    Typesafe,
    Deepseek,
    OpenaiApi,
    AnthropicApi,
    Openrouter,
    Abacus,
    Gemini,
    Groq,
    Together,
    Mistral,
    Fireworks,
    Xai,
    Perplexity,
    Deepinfra,
    ClaudeBridge,
    OpencodeBridge,
    MuseBridge,
    FreebuffBridge,
    CodexBridge,
    AntigravityBridge,
    GeminiBridge,
    GrokBridge,
    CopilotBridge,
    Loadtest,
    Local,
}

impl Transport {
    pub fn uses_api_key(&self) -> bool {
        matches!(self, Self::Typesafe)
            || self.provider_id().is_bridge()
            || self.provider_id().chat_endpoint().is_some()
    }
    /// Whether the input of a reply that is stopped half-way is known: the provider reports it
    /// at the start, or answers in one piece so that nothing is owed yet. The others report it
    /// at the end only, and a stopped call of theirs is counted by an estimate.
    #[must_use]
    pub fn counts_stopped_input(&self) -> bool {
        matches!(self, Self::AnthropicApi | Self::Typesafe | Self::Local)
    }
    pub fn provider_id(&self) -> crate::provider::ProviderId {
        match self {
            Self::OpenaiSubscription => crate::provider::ProviderId::OpenaiSubscription,
            Self::Typesafe => crate::provider::ProviderId::Typesafe,
            Self::Deepseek => crate::provider::ProviderId::Deepseek,
            Self::OpenaiApi => crate::provider::ProviderId::OpenaiApi,
            Self::AnthropicApi => crate::provider::ProviderId::AnthropicApi,
            Self::Openrouter => crate::provider::ProviderId::Openrouter,
            Self::Abacus => crate::provider::ProviderId::Abacus,
            Self::Gemini => crate::provider::ProviderId::Gemini,
            Self::Groq => crate::provider::ProviderId::Groq,
            Self::Together => crate::provider::ProviderId::Together,
            Self::Mistral => crate::provider::ProviderId::Mistral,
            Self::Fireworks => crate::provider::ProviderId::Fireworks,
            Self::Xai => crate::provider::ProviderId::Xai,
            Self::Perplexity => crate::provider::ProviderId::Perplexity,
            Self::Deepinfra => crate::provider::ProviderId::Deepinfra,
            Self::ClaudeBridge => crate::provider::ProviderId::ClaudeBridge,
            Self::OpencodeBridge => crate::provider::ProviderId::OpencodeBridge,
            Self::MuseBridge => crate::provider::ProviderId::MuseBridge,
            Self::FreebuffBridge => crate::provider::ProviderId::FreebuffBridge,
            Self::CodexBridge => crate::provider::ProviderId::CodexBridge,
            Self::AntigravityBridge => crate::provider::ProviderId::AntigravityBridge,
            Self::GeminiBridge => crate::provider::ProviderId::GeminiBridge,
            Self::GrokBridge => crate::provider::ProviderId::GrokBridge,
            Self::CopilotBridge => crate::provider::ProviderId::CopilotBridge,
            Self::Loadtest => crate::provider::ProviderId::Loadtest,
            Self::Local => crate::provider::ProviderId::Local,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Connection {
    pub id: String,
    pub owner_id: String,
    pub transport: Transport,
    /// Reference to an encrypted credential document, never a token or password.
    pub credential_ref: String,
    pub allowed_agents: BTreeSet<String>,
    pub revision: u64,
    pub revoked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelEntry {
    pub id: String,
    pub owner_id: String,
    pub connection_id: String,
    pub upstream_model: String,
    pub display_name: String,
    pub capabilities: BTreeSet<String>,
    pub allowed_agents: BTreeSet<String>,
    /// Bridge models: the paired clients (their ids) that may answer this entry's calls. Empty
    /// means any client paired with the connection's link, including ones paired later.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bridge_clients: Vec<String>,
    /// Bridge models: the route (a harness set-up of the paired client, named in its
    /// `routes.json`) that answers this entry. None means any route of the entry's provider on
    /// the owner's clients (entries saved before routes existed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_route: Option<String>,
    /// Bridge models: a run whose last model hit its usage limit waits for the reset and
    /// resumes 60 s after it. Applies to every use of this entry.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_resume_on_usage_reset: bool,
    pub revision: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
// Capabilities describe support; explicit semantic appointments select workflows.
pub enum ModelRole {
    /// The Modes default: the text model every execution mode without its own model runs on.
    #[default]
    Standard,
    /// The System default: the text model system slots (compaction, guard, naming, admission,
    /// manager) use when they name none.
    SystemDefault,
    Image,
    Voice,
    /// The critical tool guard (UI label "Critical tool guard"); falls back to the Decision default.
    Decision,
    /// The Decision default: the decision model every decision job without its own model uses.
    /// Optional; with none, decision jobs fall back as each job documents (the guard to the
    /// System default, Scout has the Helper's text model answer its pick).
    DecisionDefault,
    /// Scout: picks the parts of a large file, search or log that match the caller's focus.
    Scout,
    /// Helper: the cheap text model that writes Scout summaries with line references.
    Helper,
    /// Transcribes voice dictation audio: a speech-to-text provider model. With none assigned
    /// the local recognizer transcribes.
    Dictation,
    /// Writes the history summaries the running model may not write itself. A bridge that
    /// cannot fork may serve: each summary is a new session, not a fork.
    Compaction,
    /// Names new chats.
    SessionNaming,
    /// Writes the flag and note a finished run leaves in the session list, and its next-prompt suggestions.
    RunStatus,
    /// Message review, the text model: decides what the review's decision model leaves open.
    Manager,
    /// Message review, the decision model asked first. It may be set to none
    /// ([`RoleAssignment::none`]): then only the text model reviews.
    ReviewDecision,
}
impl ModelRole {
    pub fn label(self) -> &'static str {
        match self {
            Self::Standard => "Modes default",
            Self::SystemDefault => "System default",
            Self::Image => "Image generation",
            Self::Voice => "Voice",
            Self::Decision => "Critical guard",
            Self::DecisionDefault => "Decision default",
            Self::Scout => "Scout",
            Self::Helper => "Helper",
            Self::Dictation => "Dictation",
            Self::Compaction => "Compaction",
            Self::SessionNaming => "Session naming",
            Self::RunStatus => "Run status",
            Self::Manager => "Message review (text)",
            Self::ReviewDecision => "Message review (decision)",
        }
    }
    pub fn supported_by(self, entry: &ModelEntry) -> bool {
        entry.capabilities.contains(match self {
            Self::Standard
            | Self::SystemDefault
            | Self::Compaction
            | Self::SessionNaming
            | Self::RunStatus
            | Self::Manager
            | Self::Helper => "text",
            Self::Image => "image",
            Self::Voice => "voice",
            Self::Decision | Self::DecisionDefault | Self::Scout | Self::ReviewDecision => {
                "decision"
            }
            Self::Dictation => "transcription",
        })
    }
    /// The defaults an empty slot falls back to, in order. System slots use the System
    /// default, then (for an agent that has none yet) the Modes default; the defaults
    /// themselves never fall back to each other.
    pub fn defaults(self) -> &'static [ModelRole] {
        match self {
            Self::Standard | Self::SystemDefault | Self::DecisionDefault => &[],
            Self::Compaction
            | Self::SessionNaming
            | Self::RunStatus
            | Self::Manager
            | Self::Helper => &[Self::SystemDefault, Self::Standard],
            Self::Decision | Self::Scout | Self::ReviewDecision => &[Self::DecisionDefault],
            Self::Image | Self::Voice | Self::Dictation => &[Self::Standard],
        }
    }
    /// Whether the job may be appointed no model at all, not even its default.
    pub fn may_be_none(self) -> bool {
        self == Self::ReviewDecision
    }
}

/// Accepts and drops a retired key in saved records (per-agent token limits, which calls now
/// take from the provider catalog, and the legacy backup groups and assignments). Never serialized.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Retired;
impl<'de> Deserialize<'de> for Retired {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(deserializer).map(|_| Self)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentModels {
    #[serde(default, rename = "limits", skip_serializing)]
    pub retired_limits: Retired,
    /// Per-entry default reasoning effort for this agent; absent means the provider default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub efforts: BTreeMap<String, String>,
    pub agent_id: String,
    pub owner_id: String,
    pub entry_ids: Vec<String>,
    #[serde(deserialize_with = "roles_without_retired")]
    pub roles: BTreeMap<ModelRole, RoleAssignment>,
    /// Text model per execution mode id (ask, plan, auto, or a custom mode); a mode without
    /// one uses the Standard (Text) appointment.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub mode_models: BTreeMap<String, String>,
    /// Ordered backups per roster entry: a call on that entry moves to the next alias when the
    /// backup policy allows. Every alias is another entry of this roster.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub aliases: BTreeMap<String, Vec<String>>,
    /// Compaction limits per roster entry for this agent; an entry without a row uses the
    /// defaults in `compaction::limits`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub compaction: BTreeMap<String, crate::compaction::ModelCompaction>,
    pub revision: u64,
}
/// Saved rosters may still appoint the retired Premium, Vision and Message admission
/// roles, dropped on load (a vision-capable running model reads images itself), or the retired
/// System role, which fills the session naming and manager slots it does not name.
/// Names this version does not know are dropped too.
fn roles_without_retired<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<BTreeMap<ModelRole, RoleAssignment>, D::Error> {
    let mut raw = BTreeMap::<String, RoleAssignment>::deserialize(deserializer)?;
    raw.remove("premium");
    raw.remove("vision");
    raw.remove("admission");
    let system = raw.remove("system");
    // A job this version does not know was saved by a later one: without it the agent keeps its
    // other models instead of losing them all.
    let mut roles = raw
        .into_iter()
        .filter_map(|(role, appointment)| {
            serde_json::from_value(serde_json::Value::String(role))
                .ok()
                .map(|role| (role, appointment))
        })
        .collect::<BTreeMap<_, _>>();
    if let Some(system) = system {
        for slot in [ModelRole::SessionNaming, ModelRole::Manager] {
            roles.entry(slot).or_insert_with(|| system.clone());
        }
    }
    Ok(roles)
}
impl AgentModels {
    fn validate_aliases(&self) -> Result<()> {
        for (id, aliases) in &self.aliases {
            let unique: BTreeSet<_> = aliases.iter().collect();
            if !self.entry_ids.contains(id)
                || aliases.is_empty()
                || aliases.len() >= MAX_CANDIDATES
                || unique.len() != aliases.len()
                || aliases
                    .iter()
                    .any(|a| a == id || !self.entry_ids.contains(a))
            {
                bail!("Invalid model aliases");
            }
        }
        Ok(())
    }
    /// Drop aliases, alias lists, mode models and compaction rows naming entries no longer in
    /// the roster, and compaction rows that set nothing.
    pub fn prune_references(&mut self) {
        let roster = &self.entry_ids;
        self.aliases.retain(|id, aliases| {
            aliases.retain(|alias| alias != id && roster.contains(alias));
            roster.contains(id) && !aliases.is_empty()
        });
        self.mode_models.retain(|_, id| roster.contains(id));
        self.compaction
            .retain(|id, row| roster.contains(id) && !row.is_blank());
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleAssignment {
    pub entry_id: String,
    /// Retired role-level backups; aliases now belong to each roster entry.
    #[serde(default, rename = "backup_entry_ids", skip_serializing)]
    pub retired_backups: Retired,
}
impl RoleAssignment {
    pub fn new(entry_id: impl Into<String>) -> Self {
        Self {
            entry_id: entry_id.into(),
            retired_backups: Retired,
        }
    }
    /// "None" chosen for a job that may do without a model ([`ModelRole::may_be_none`]).
    pub fn is_none(&self) -> bool {
        self.entry_id.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    #[serde(default, rename = "limits", skip_serializing)]
    pub retired_limits: Retired,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    #[serde(default)]
    pub platform: Option<crate::account_catalog::PlatformPin>,
    pub entry_id: String,
    pub entry_revision: u64,
    pub connection_id: String,
    pub connection_revision: u64,
    /// Who added the connection, when the plan was made: the agent owner's own models and
    /// catalog models follow different tier rules (`LiveAccess::model_allowed`). Checks of a
    /// stored plan read the live catalog instead.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub connection_owner_id: String,
    pub credential_ref: String,
    pub transport: Transport,
    pub upstream_model: String,
    /// The entry accepts image input, so sent images may go to it directly.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vision: bool,
    /// The entry's `bridge_clients`: who may answer a bridge call for this candidate.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bridge_clients: Vec<String>,
    /// The entry's `bridge_route`: which route of those clients answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge_route: Option<String>,
    /// The model's own usage-limit auto-resume choice (catalog value for catalog models).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto_resume_on_usage_reset: bool,
}

impl Candidate {
    /// Whether a call for `requester` on this candidate is the link owner's own chat. Only such
    /// calls may reach a bridge client running outside its sandbox (personal-use mode, the
    /// harness's own tools on). `connection_owner_id` must come from the live catalog
    /// (`run_candidate` sets it); an empty requester or owner is never the owner.
    pub fn owner_chat(&self, requester: &str) -> bool {
        !requester.is_empty() && requester == self.connection_owner_id
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionPlan {
    pub version: u32,
    /// Retired legacy-assignment revisions; plans saved before aliases may still hold them.
    #[serde(default, rename = "assignment_revision", skip_serializing)]
    pub retired_revisions: Retired,
    #[serde(default, rename = "group_revision", skip_serializing)]
    pub retired_group_revision: Retired,
    pub agent_id: String,
    pub owner_id: String,
    pub candidates: Vec<Candidate>,
    #[serde(default)]
    pub role: ModelRole,
    #[serde(default)]
    pub custom_entry_id: Option<String>,
    #[serde(default)]
    pub roster_revision: u64,
    #[serde(default)]
    pub catalog_revision: u64,
    /// The agent's effective backup policy, pinned when the plan is admitted; plans without one
    /// follow the live app policy.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_policy: Option<crate::backup_policy::BackupPolicy>,
    /// What answers when the owner's catalog switch refuses every candidate
    /// (`Runtime::pin_model_plan`). Known only between resolving and pinning, never saved.
    #[serde(skip)]
    pub stand_ins: Vec<Candidate>,
}

impl SelectionPlan {
    /// Whether this freshly resolved plan still has `entry_id` for its job, as one of its models
    /// or as a stand-in while the owner's catalog switch refuses them.
    #[must_use]
    pub fn offers(&self, entry_id: &str) -> bool {
        self.candidates
            .iter()
            .chain(&self.stand_ins)
            .any(|candidate| candidate.entry_id == entry_id)
    }

    /// Keeps the first model, for a call that has no use for backups: they only stand in for it
    /// while the owner's catalog switch refuses it. Call it before pinning, so that no backup
    /// is read or checked for nothing; the pinned plan may then hold more than one stand-in.
    pub fn keep_first(&mut self) {
        let backups = self.candidates.split_off(self.candidates.len().min(1));
        self.stand_ins
            .retain(|own| !backups.iter().any(|backup| backup.entry_id == own.entry_id));
        self.stand_ins.splice(0..0, backups);
    }
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"-._:".contains(&c))
}

impl SelectionPlan {
    /// The backup policy pinned at admission, or the live app policy for an older plan.
    pub fn policy(&self) -> crate::backup_policy::BackupPolicy {
        self.backup_policy
            .clone()
            .unwrap_or_else(crate::backup_policy::BackupPolicy::live)
    }

    /// Live authorization is separate from snapshot revision: ordinary edits do not
    /// reroute a run, but deletion, credential replacement, or revocation blocks it.
    pub fn authorize_candidate(
        &self,
        index: usize,
        entries: &BTreeMap<String, ModelEntry>,
        connections: &BTreeMap<String, Connection>,
    ) -> Result<&Candidate> {
        let candidate = self
            .candidates
            .get(index)
            .ok_or_else(|| anyhow::anyhow!("Selection candidates exhausted"))?;
        let entry = entries
            .get(&candidate.entry_id)
            .ok_or_else(|| anyhow::anyhow!("Model entry removed"))?;
        let connection = connections
            .get(&candidate.connection_id)
            .ok_or_else(|| anyhow::anyhow!("Model connection removed"))?;
        // Ownership permits administration, never implicit runtime sharing between agents.
        if entry.id != candidate.entry_id
            || connection.id != candidate.connection_id
            || connection.revoked
            || connection.credential_ref != candidate.credential_ref
            || connection.transport != candidate.transport
            || !entry.allowed_agents.contains(&self.agent_id)
            || !connection.allowed_agents.contains(&self.agent_id)
        {
            bail!("Pinned model candidate is no longer authorized");
        }
        Ok(candidate)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureKind {
    Transient,
    QuotaExhausted,
    InvalidCredentials,
    ModelUnavailable,
    MalformedRequest,
    /// The provider rejected the request because prompt + requested output exceeds its
    /// context window; one bounded fold and resend can still succeed.
    ContextLimit,
    Cancelled,
    PolicyRejected,
    Protocol,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FailoverState {
    pub candidate_index: usize,
    pub retries: u8,
    pub response_started: bool,
    pub uncertain_tool_effect: bool,
    pub history: Vec<FailoverEvent>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FailoverEvent {
    pub from_entry_id: String,
    pub to_entry_id: String,
    pub reason: FailureKind,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NextAction {
    Retry,
    Backup,
    Terminal,
}
impl Default for FailoverState {
    fn default() -> Self {
        Self {
            candidate_index: 0,
            retries: 0,
            response_started: false,
            uncertain_tool_effect: false,
            history: Vec::new(),
        }
    }
}
impl FailoverState {
    /// Classify one failure under the plan's backup policy: temporary errors retry on the same
    /// model first, then any switchable failure moves to the next alias. Never replays partial
    /// output or uncertain effects. Caller must durably save this state before redispatch.
    pub fn failed(
        &mut self,
        plan: &SelectionPlan,
        kind: FailureKind,
        policy: &crate::backup_policy::BackupPolicy,
    ) -> NextAction {
        if self.response_started
            || self.uncertain_tool_effect
            || self.candidate_index >= plan.candidates.len()
            || matches!(
                kind,
                FailureKind::MalformedRequest
                    | FailureKind::Cancelled
                    | FailureKind::PolicyRejected
                    | FailureKind::Protocol
            )
        {
            return NextAction::Terminal;
        }
        if kind == FailureKind::Transient && self.retries < policy.same_model_retries {
            self.retries += 1;
            return NextAction::Retry;
        }
        let next = self.candidate_index + 1;
        if next >= plan.candidates.len() || !policy.switches(kind) {
            return NextAction::Terminal;
        }
        self.history.push(FailoverEvent {
            from_entry_id: plan.candidates[self.candidate_index].entry_id.clone(),
            to_entry_id: plan.candidates[next].entry_id.clone(),
            reason: kind,
        });
        self.candidate_index = next;
        self.retries = 0;
        NextAction::Backup
    }
}

#[cfg(test)]
mod tests {
    /// #435: every refusal built from a `GrantFailure` is one `refusal_reason` shows.
    #[test]
    fn grant_refusals_are_shown_by_name() {
        use super::{GrantFailure::*, NOT_AUTHORIZED, ROLE_NOT_AUTHORIZED};
        for failure in [
            Missing,
            ModelNotGranted,
            ConnectionNotGranted,
            ConnectionRevoked,
            LacksCapability,
        ] {
            for prefix in [NOT_AUTHORIZED, ROLE_NOT_AUTHORIZED] {
                let text = format!("{prefix}: {}", failure.refusal());
                assert_eq!(
                    super::refusal_reason(&anyhow::anyhow!(text.clone())),
                    Some(text)
                );
            }
            assert!(
                !failure.problem().contains("Model Catalog"),
                "an owner's own step"
            );
        }
        let capability = "Role entry is outside roster or lacks required capability";
        assert_eq!(
            super::refusal_reason(&anyhow::anyhow!(capability)),
            Some(capability.to_owned())
        );
    }
    use super::*;
    use crate::backup_policy::BackupPolicy;
    use serde_json::json;

    fn role(entry_id: &str) -> RoleAssignment {
        RoleAssignment::new(entry_id)
    }
    /// Roster a, b, c on distinct connections; Standard is a with aliases c then b.
    fn catalog_fixture() -> Catalog {
        let mut entries = BTreeMap::new();
        let mut connections = BTreeMap::new();
        for id in ["a", "b", "c"] {
            connections.insert(
                id.into(),
                Connection {
                    id: id.into(),
                    owner_id: "owner".into(),
                    transport: Transport::OpenaiSubscription,
                    credential_ref: format!("credential:{id}"),
                    allowed_agents: BTreeSet::from(["agent-a".into()]),
                    revision: 1,
                    revoked: false,
                },
            );
            entries.insert(
                id.into(),
                ModelEntry {
                    id: id.into(),
                    owner_id: "owner".into(),
                    connection_id: id.into(),
                    upstream_model: "same-upstream".into(),
                    display_name: id.into(),
                    capabilities: BTreeSet::from(["text".into()]),
                    allowed_agents: BTreeSet::from(["agent-a".into()]),
                    bridge_clients: Vec::new(),
                    bridge_route: None,
                    auto_resume_on_usage_reset: false,
                    revision: 1,
                },
            );
        }
        let roster = AgentModels {
            retired_limits: Retired,
            efforts: BTreeMap::new(),
            agent_id: "agent-a".into(),
            owner_id: "owner".into(),
            entry_ids: vec!["a".into(), "b".into(), "c".into()],
            roles: BTreeMap::from([(ModelRole::Standard, role("a"))]),
            mode_models: Default::default(),
            aliases: BTreeMap::from([("a".into(), vec!["c".into(), "b".into()])]),
            compaction: BTreeMap::new(),
            revision: 1,
        };
        Catalog {
            revision: 0,
            platform_sources: BTreeMap::new(),
            entries,
            connections,
            retired_groups: Retired,
            retired_assignments: Retired,
            agent_models: BTreeMap::from([("agent-a".into(), roster)]),
            owner_id: String::new(),
        }
    }
    fn ids(plan: &SelectionPlan) -> Vec<&str> {
        plan.candidates
            .iter()
            .map(|c| c.entry_id.as_str())
            .collect()
    }
    #[test]
    fn retired_keys_in_saved_catalogs_rosters_and_plans_are_ignored() {
        let c = catalog_fixture();
        let mut saved = serde_json::to_value(&c).unwrap();
        assert!(saved.get("groups").is_none() && saved.get("assignments").is_none());
        saved["groups"] = json!({});
        saved["assignments"] = json!({});
        let roster = &mut saved["agent_models"]["agent-a"];
        roster["limits"] = json!({"a":{"input_tokens":150_000,"output_tokens":2_000}});
        roster["roles"]["standard"]["backup_entry_ids"] = json!([]);
        assert_eq!(serde_json::from_value::<Catalog>(saved).unwrap(), c);
        let plan = c.resolve("agent-a").unwrap();
        let mut saved = serde_json::to_value(&plan).unwrap();
        assert!(saved["candidates"][0].get("limits").is_none());
        saved["candidates"][0]["limits"] = json!({"input_tokens":1,"output_tokens":1});
        saved["assignment_revision"] = json!(1);
        saved["group_revision"] = json!(null);
        assert_eq!(
            serde_json::from_value::<SelectionPlan>(saved).unwrap(),
            plan
        );
    }
    /// Catalog backups come first, chained and without repeats, then the agent's aliases;
    /// the list stops at MAX_CANDIDATES.
    #[test]
    fn catalog_backups_chain_before_aliases_once_each() {
        let mut c = catalog_fixture();
        let pin = |id: &str, backups: &[&str]| crate::account_catalog::PlatformPin {
            publication_revision: 1,
            entry: crate::platform_catalog::Entry {
                id: id.into(),
                display_name: id.into(),
                upstream_model: "deepseek-chat".into(),
                transport: Transport::Deepseek,
                capabilities: BTreeSet::from(["text".into()]),
                bridge_client: None,
                bridge_route: None,
                compaction: Default::default(),
                effort: None,
                backups: backups.iter().map(|b| (*b).to_owned()).collect(),
                auto_resume_on_usage_reset: false,
                administrators_only: false,
            },
            credential_generation: "g".into(),
        };
        c.platform_sources
            .insert("platform:p".into(), pin("p", &["q"]));
        c.platform_sources
            .insert("platform:q".into(), pin("q", &["p", "r"]));
        c.platform_sources
            .insert("platform:r".into(), pin("r", &[]));
        let mut roster = c.agent_models["agent-a"].clone();
        roster
            .aliases
            .insert("platform:p".into(), vec!["a".into(), "platform:r".into()]);
        assert_eq!(
            c.backup_order(&roster, "platform:p"),
            ["platform:p", "platform:q", "platform:r", "a"]
        );
        let many: Vec<String> = (0..12).map(|i| format!("x{i}")).collect();
        roster.aliases.insert("platform:p".into(), many);
        assert_eq!(c.backup_order(&roster, "platform:p").len(), MAX_CANDIDATES);
    }
    #[test]
    fn aliases_follow_the_selected_entry_in_order() {
        let mut c = catalog_fixture();
        c.validate().unwrap();
        assert_eq!(ids(&c.resolve("agent-a").unwrap()), vec!["a", "c", "b"]);
        // A custom choice brings its own aliases; one without any runs alone.
        assert_eq!(ids(&c.resolve_custom("agent-a", "b").unwrap()), vec!["b"]);
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.aliases.insert("b".into(), vec!["a".into()]);
        assert_eq!(
            ids(&c.resolve_custom("agent-a", "b").unwrap()),
            vec!["b", "a"]
        );
        let plan = c.resolve("agent-a").unwrap();
        assert_ne!(
            plan.candidates[0].credential_ref,
            plan.candidates[1].credential_ref
        );
        assert_eq!(plan.version, 2);
        assert!(plan.backup_policy.is_none());
    }
    #[test]
    fn invalid_aliases_are_rejected_and_pruning_follows_the_roster() {
        for aliases in [
            vec!["a".to_owned()],
            vec!["b".into(), "b".into()],
            vec!["outside".into()],
            vec![],
        ] {
            let mut c = catalog_fixture();
            c.agent_models
                .get_mut("agent-a")
                .unwrap()
                .aliases
                .insert("a".into(), aliases);
            assert!(c.validate().is_err());
        }
        let mut c = catalog_fixture();
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.entry_ids.retain(|id| id != "c");
        roster.prune_references();
        assert_eq!(roster.aliases["a"], vec!["b"]);
        roster.entry_ids.retain(|id| id != "b");
        roster.prune_references();
        assert!(roster.aliases.is_empty());
    }
    #[test]
    fn unusable_aliases_are_skipped_but_the_selected_entry_must_be_usable() {
        let mut c = catalog_fixture();
        c.connections.get_mut("c").unwrap().revoked = true;
        assert_eq!(ids(&c.resolve("agent-a").unwrap()), vec!["a", "b"]);
        c.entries.get_mut("b").unwrap().allowed_agents.clear();
        assert_eq!(ids(&c.resolve("agent-a").unwrap()), vec!["a"]);
        c.entries.get_mut("a").unwrap().allowed_agents.clear();
        assert!(c.resolve("agent-a").is_err());
    }
    #[test]
    fn default_efforts_pin_per_candidate_and_stay_inside_the_roster() {
        let mut c = catalog_fixture();
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.efforts.insert("a".into(), "high".into());
        c.validate().unwrap();
        let plan = c.resolve("agent-a").unwrap();
        assert_eq!(plan.candidates[0].default_effort.as_deref(), Some("high"));
        assert!(plan.candidates[1..]
            .iter()
            .all(|c| c.default_effort.is_none()));
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.efforts.insert("a".into(), "turbo".into());
        assert!(c.validate().is_err());
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.efforts.clear();
        roster.efforts.insert("outside".into(), "low".into());
        assert!(c.validate().is_err());
    }
    #[test]
    fn compaction_rows_and_role_stay_inside_the_roster_and_need_text() {
        let mut c = catalog_fixture();
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        let row = crate::compaction::ModelCompaction {
            trigger_tokens: Some(50_000),
            ..Default::default()
        };
        roster.compaction.insert("a".into(), row.clone());
        roster
            .roles
            .insert(ModelRole::Compaction, RoleAssignment::new("b"));
        c.validate().unwrap();
        assert_eq!(
            c.resolve_role("agent-a", ModelRole::Compaction)
                .unwrap()
                .role,
            ModelRole::Compaction
        );
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.compaction.insert("outside".into(), row.clone());
        assert!(c.validate().is_err());
        // Pruning drops rows of removed models and rows that set nothing.
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.compaction.insert("c".into(), Default::default());
        roster.entry_ids.retain(|id| id != "a");
        roster.prune_references();
        assert!(roster.compaction.is_empty());
        roster.compaction.insert(
            "b".into(),
            crate::compaction::ModelCompaction {
                output_tokens: Some(0),
                ..Default::default()
            },
        );
        assert!(c.validate().is_err());
        c.entries.get_mut("b").unwrap().capabilities.remove("text");
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.compaction.clear();
        assert!(c.validate().is_err(), "Compaction needs a text model");
    }
    #[test]
    fn decision_requires_an_explicit_compatible_role() {
        let mut c = catalog_fixture();
        c.entries
            .get_mut("b")
            .unwrap()
            .capabilities
            .insert("decision".into());
        assert!(c.resolve_role("agent-a", ModelRole::Decision).is_err());
        c.agent_models
            .get_mut("agent-a")
            .unwrap()
            .roles
            .insert(ModelRole::Decision, role("b"));
        assert_eq!(
            c.resolve_role("agent-a", ModelRole::Decision)
                .unwrap()
                .candidates[0]
                .entry_id,
            "b"
        );
        assert_eq!(
            serde_json::to_value(ModelRole::Decision).unwrap(),
            "decision"
        );
        assert_eq!(c.resolve("agent-a").unwrap().candidates[0].entry_id, "a");
        c.entries
            .get_mut("b")
            .unwrap()
            .capabilities
            .remove("decision");
        assert!(c.resolve_role("agent-a", ModelRole::Decision).is_err());
    }
    #[test]
    fn decision_jobs_use_the_decision_default_and_helper_the_system_default() {
        let mut c = catalog_fixture();
        c.entries
            .get_mut("b")
            .unwrap()
            .capabilities
            .insert("decision".into());
        // No Decision default: Scout has no model; Helper runs on the System default.
        assert!(c.resolve_role("agent-a", ModelRole::Scout).is_err());
        let helper = c.resolve_role("agent-a", ModelRole::Helper).unwrap();
        assert_eq!(helper.candidates[0].entry_id, "a");
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.roles.insert(ModelRole::DecisionDefault, role("b"));
        for job in [ModelRole::Decision, ModelRole::Scout] {
            assert_eq!(
                c.resolve_role("agent-a", job).unwrap().candidates[0].entry_id,
                "b"
            );
        }
        assert_eq!(
            c.resolve_guard("agent-a").unwrap()[0].role,
            ModelRole::Decision
        );
        assert_eq!(
            serde_json::to_value(ModelRole::DecisionDefault).unwrap(),
            "decision_default"
        );
    }
    #[test]
    fn the_guard_tries_decision_then_its_aliases_then_the_default() {
        let mut c = catalog_fixture();
        // No Decision model: the Default model and its aliases.
        let plans = c.resolve_guard("agent-a").unwrap();
        let order: Vec<(&str, ModelRole)> = plans
            .iter()
            .map(|p| (p.candidates[0].entry_id.as_str(), p.role))
            .collect();
        assert_eq!(
            order,
            [
                ("a", ModelRole::Standard),
                ("c", ModelRole::Standard),
                ("b", ModelRole::Standard)
            ]
        );
        assert!(plans.iter().all(|p| p.candidates.len() == 1));
        c.entries
            .get_mut("b")
            .unwrap()
            .capabilities
            .insert("decision".into());
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.roles.insert(ModelRole::Decision, role("b"));
        roster.aliases.insert("b".into(), vec!["a".into()]);
        let order: Vec<(String, ModelRole)> = c
            .resolve_guard("agent-a")
            .unwrap()
            .into_iter()
            .map(|p| (p.candidates[0].entry_id.clone(), p.role))
            .collect();
        assert_eq!(
            order,
            [
                ("b".to_owned(), ModelRole::Decision),
                ("a".to_owned(), ModelRole::Standard),
                ("c".to_owned(), ModelRole::Standard)
            ]
        );
        // Without an alias of its own, the decision model still has the System default behind it.
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.aliases.remove("b");
        roster.roles.insert(ModelRole::SystemDefault, role("c"));
        let order: Vec<String> = c
            .resolve_guard("agent-a")
            .unwrap()
            .into_iter()
            .map(|p| p.candidates[0].entry_id.clone())
            .collect();
        assert_eq!(order, ["b", "c"]);
        let probe = c.resolve_guard_entry("agent-a", "b").unwrap();
        assert_eq!(
            (probe.role, probe.candidates.len()),
            (ModelRole::Decision, 1)
        );
        assert_eq!(
            c.resolve_guard_entry("agent-a", "a").unwrap().role,
            ModelRole::Standard
        );
        assert!(c.resolve_guard_entry("agent-a", "outside").is_err());
    }
    #[test]
    fn modes_use_their_own_text_model_or_fall_back_to_text() {
        let mut c = catalog_fixture();
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.mode_models.insert("plan".into(), "b".into());
        c.validate().unwrap();
        assert_eq!(
            ids(&c.resolve_mode("agent-a", Some("plan")).unwrap()),
            vec!["b"]
        );
        assert_eq!(
            ids(&c.resolve_mode("agent-a", Some("ask")).unwrap()),
            vec!["a", "c", "b"]
        );
        assert_eq!(
            ids(&c.resolve_mode("agent-a", None).unwrap()),
            vec!["a", "c", "b"]
        );
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.mode_models.insert("auto".into(), "outside".into());
        assert!(c.validate().is_err());
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.entry_ids.retain(|id| id != "b");
        roster.prune_references();
        assert!(!roster.mode_models.contains_key("plan"));
    }
    #[test]
    fn a_saved_premium_role_is_dropped_on_load() {
        let c = catalog_fixture();
        let mut saved = serde_json::to_value(&c).unwrap();
        saved["agent_models"]["agent-a"]["roles"]["premium"] = json!({"entry_id":"b"});
        let loaded: Catalog = serde_json::from_value(saved).unwrap();
        assert_eq!(loaded, c);
        assert_eq!(ModelRole::Standard.label(), "Modes default");
    }
    #[test]
    fn system_slots_use_the_system_default_and_modes_never_do() {
        let mut c = catalog_fixture();
        // No System default yet: system slots and the guard use the Modes default.
        assert_eq!(
            ids(&c.resolve_role("agent-a", ModelRole::SessionNaming).unwrap()),
            vec!["a", "c", "b"]
        );
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.roles.insert(ModelRole::SystemDefault, role("b"));
        c.validate().unwrap();
        for slot in [
            ModelRole::Compaction,
            ModelRole::SessionNaming,
            ModelRole::Manager,
        ] {
            assert_eq!(ids(&c.resolve_role("agent-a", slot).unwrap()), vec!["b"]);
        }
        assert_eq!(
            c.resolve_guard("agent-a").unwrap()[0].candidates[0].entry_id,
            "b"
        );
        assert_eq!(
            ids(&c.resolve_mode("agent-a", Some("ask")).unwrap()),
            vec!["a", "c", "b"]
        );
        // Without a Modes default a mode with no model of its own refuses to start.
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.roles.remove(&ModelRole::Standard);
        assert!(c.resolve_mode("agent-a", Some("ask")).is_err());
        assert_eq!(
            ids(&c.resolve_role("agent-a", ModelRole::Manager).unwrap()),
            vec!["b"]
        );
    }
    /// The review's decision model: its own, else the Decision default, else none; and an
    /// explicit none, which no other job may have.
    #[test]
    fn the_message_review_may_have_no_decision_model() {
        let mut c = catalog_fixture();
        let decision = |c: &Catalog| c.resolve_role("agent-a", ModelRole::ReviewDecision);
        assert!(decision(&c).is_err());
        let entry = c.entries.get_mut("b").unwrap();
        entry.capabilities = BTreeSet::from(["decision".into()]);
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.roles.insert(ModelRole::DecisionDefault, role("b"));
        c.validate().unwrap();
        assert_eq!(ids(&decision(&c).unwrap()), vec!["b"]);
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.roles.insert(ModelRole::ReviewDecision, role(""));
        c.validate().unwrap();
        assert!(decision(&c).is_err());
        let saved = serde_json::to_value(&c).unwrap();
        assert_eq!(serde_json::from_value::<Catalog>(saved).unwrap(), c);
        let roster = c.agent_models.get_mut("agent-a").unwrap();
        roster.roles.insert(ModelRole::Decision, role(""));
        assert!(c.validate().is_err());
    }
    #[test]
    fn saved_system_and_vision_roles_map_on_load() {
        let c = catalog_fixture();
        let mut saved = serde_json::to_value(&c).unwrap();
        let roles = &mut saved["agent_models"]["agent-a"]["roles"];
        roles["system"] = json!({"entry_id":"b"});
        roles["manager"] = json!({"entry_id":"c"});
        roles["vision"] = json!({"entry_id":"a"});
        roles["admission"] = json!({"entry_id":"a"});
        roles["from_a_later_version"] = json!({"entry_id":"a"});
        let loaded: Catalog = serde_json::from_value(saved).unwrap();
        let roles = &loaded.agent_models["agent-a"].roles;
        assert_eq!(roles[&ModelRole::SessionNaming].entry_id, "b");
        assert_eq!(roles[&ModelRole::Manager].entry_id, "c");
        // The retired Vision and Message admission roles and an unknown job are dropped.
        assert_eq!(roles.len(), c.agent_models["agent-a"].roles.len() + 2);
    }
    #[test]
    fn roles_and_custom_selections_stay_explicit_and_pinned() {
        let mut catalog = catalog_fixture();
        let standard = catalog.resolve("agent-a").unwrap();
        // An unassigned text slot inherits the Default model; a missing Default is an error.
        let inherited = catalog.resolve_role("agent-a", ModelRole::Manager).unwrap();
        assert_eq!(
            (inherited.role, ids(&inherited)),
            (ModelRole::Manager, ids(&standard))
        );
        let mut no_default = catalog.clone();
        let roster = no_default.agent_models.get_mut("agent-a").unwrap();
        roster.roles.remove(&ModelRole::Standard);
        assert!(no_default
            .resolve_role("agent-a", ModelRole::Manager)
            .is_err());
        let roster = catalog.agent_models.get_mut("agent-a").unwrap();
        roster.roles.insert(ModelRole::Manager, role("b"));
        roster.aliases.insert("b".into(), vec!["a".into()]);
        let system = catalog.resolve_role("agent-a", ModelRole::Manager).unwrap();
        assert_eq!(system.role, ModelRole::Manager);
        assert_eq!(ids(&system), vec!["b", "a"]);
        let custom = catalog.resolve_custom("agent-a", "c").unwrap();
        assert_eq!(custom.custom_entry_id.as_deref(), Some("c"));
        assert_eq!(custom.candidates.len(), 1);
        assert_eq!(catalog.resolve("agent-a").unwrap(), standard);
        let roster = catalog.agent_models.get_mut("agent-a").unwrap();
        roster.roles.get_mut(&ModelRole::Manager).unwrap().entry_id = "c".into();
        assert_eq!(system.candidates[0].entry_id, "b");
        assert_eq!(system.roster_revision, 1);
        let mut failed = FailoverState::default();
        assert_eq!(
            failed.failed(
                &system,
                FailureKind::ModelUnavailable,
                &BackupPolicy::default()
            ),
            NextAction::Backup
        );
        assert_eq!(failed.history[0].to_entry_id, "a");
    }
    #[test]
    fn every_role_checks_capability_roster_and_both_explicit_grants() {
        let mut catalog = catalog_fixture();
        for model_role in [ModelRole::Image, ModelRole::Voice] {
            catalog
                .agent_models
                .get_mut("agent-a")
                .unwrap()
                .roles
                .insert(model_role, role("a"));
            assert!(catalog.resolve_role("agent-a", model_role).is_err());
        }
        assert!(!catalog.resolve("agent-a").unwrap().candidates[0].vision);
        assert!(
            serde_json::to_value(&catalog.resolve("agent-a").unwrap().candidates[0])
                .unwrap()
                .get("vision")
                .is_none()
        );
        catalog.entries.get_mut("a").unwrap().capabilities.extend([
            "vision".into(),
            "image".into(),
            "voice".into(),
        ]);
        for model_role in [ModelRole::Image, ModelRole::Voice] {
            // Aliases without the role's capability are left out of the plan.
            assert_eq!(
                ids(&catalog.resolve_role("agent-a", model_role).unwrap()),
                vec!["a"]
            );
        }
        // The plan pins whether each candidate reads images, so the loop can send them directly.
        assert!(catalog.resolve("agent-a").unwrap().candidates[0].vision);
        catalog.entries.get_mut("a").unwrap().allowed_agents.clear();
        assert!(catalog.resolve_role("agent-a", ModelRole::Voice).is_err());
        catalog
            .entries
            .get_mut("a")
            .unwrap()
            .allowed_agents
            .insert("agent-a".into());
        catalog
            .connections
            .get_mut("a")
            .unwrap()
            .allowed_agents
            .clear();
        assert!(catalog.resolve_role("agent-a", ModelRole::Voice).is_err());
        catalog
            .connections
            .get_mut("a")
            .unwrap()
            .allowed_agents
            .insert("agent-a".into());
        catalog
            .agent_models
            .get_mut("agent-a")
            .unwrap()
            .entry_ids
            .retain(|id| id != "a");
        assert!(catalog.resolve_custom("agent-a", "a").is_err());
        assert!(catalog.validate().is_err());
    }
    #[test]
    fn editing_the_roster_does_not_reroute_a_pinned_plan() {
        let mut c = catalog_fixture();
        let p = c.resolve("agent-a").unwrap();
        c.agent_models
            .get_mut("agent-a")
            .unwrap()
            .roles
            .insert(ModelRole::Standard, role("b"));
        c.entries.get_mut("a").unwrap().upstream_model = "changed".into();
        assert_eq!(
            p.authorize_candidate(0, &c.entries, &c.connections)
                .unwrap()
                .upstream_model,
            "same-upstream"
        );
        assert_eq!(c.resolve("agent-a").unwrap().candidates[0].entry_id, "b");
    }
    #[test]
    fn revoked_or_replaced_connections_are_not_silently_used() {
        let mut c = catalog_fixture();
        let p = c.resolve("agent-a").unwrap();
        c.connections.get_mut("c").unwrap().revoked = true;
        assert!(p
            .authorize_candidate(1, &c.entries, &c.connections)
            .is_err());
        c.connections.get_mut("a").unwrap().credential_ref = "new-credential".into();
        assert!(p
            .authorize_candidate(0, &c.entries, &c.connections)
            .is_err());
        c.connections.get_mut("b").unwrap().allowed_agents.clear();
        assert!(p
            .authorize_candidate(2, &c.entries, &c.connections)
            .is_err());
    }
    #[test]
    fn bounded_retry_then_ordered_failover_then_terminal() {
        let p = catalog_fixture().resolve("agent-a").unwrap();
        let policy = BackupPolicy::default();
        let mut s = FailoverState::default();
        assert_eq!(
            s.failed(&p, FailureKind::Transient, &policy),
            NextAction::Retry
        );
        assert_eq!(
            s.failed(&p, FailureKind::Transient, &policy),
            NextAction::Retry
        );
        assert_eq!(
            s.failed(&p, FailureKind::Transient, &policy),
            NextAction::Backup
        );
        assert_eq!(s.history[0].to_entry_id, "c");
        assert_eq!(
            s.failed(&p, FailureKind::QuotaExhausted, &policy),
            NextAction::Backup
        );
        assert_eq!(s.history[1].to_entry_id, "b");
        assert_eq!(
            s.failed(&p, FailureKind::InvalidCredentials, &policy),
            NextAction::Terminal
        );
    }
    #[test]
    fn the_policy_sets_retries_and_which_failures_switch() {
        let p = catalog_fixture().resolve("agent-a").unwrap();
        let mut policy = BackupPolicy::default();
        policy.same_model_retries = 0;
        policy.switch_on.quota_exhausted = false;
        let mut s = FailoverState::default();
        assert_eq!(
            s.failed(&p, FailureKind::QuotaExhausted, &policy),
            NextAction::Terminal
        );
        assert_eq!(
            s.failed(&p, FailureKind::Transient, &policy),
            NextAction::Backup
        );
        policy.switch_on.transient = false;
        assert_eq!(
            s.failed(&p, FailureKind::Transient, &policy),
            NextAction::Terminal
        );
    }
    #[test]
    fn unsafe_failures_never_failover() {
        let p = catalog_fixture().resolve("agent-a").unwrap();
        let policy = BackupPolicy::default();
        for kind in [
            FailureKind::MalformedRequest,
            FailureKind::Cancelled,
            FailureKind::PolicyRejected,
            FailureKind::Protocol,
        ] {
            assert_eq!(
                FailoverState::default().failed(&p, kind, &policy),
                NextAction::Terminal
            );
        }
        let mut s = FailoverState {
            response_started: true,
            ..Default::default()
        };
        assert_eq!(
            s.failed(&p, FailureKind::Transient, &policy),
            NextAction::Terminal
        );
        let mut s = FailoverState {
            uncertain_tool_effect: true,
            ..Default::default()
        };
        assert_eq!(
            s.failed(&p, FailureKind::ModelUnavailable, &policy),
            NextAction::Terminal
        );
    }
    #[test]
    fn snapshot_and_history_round_trip() {
        let mut p = catalog_fixture().resolve("agent-a").unwrap();
        p.backup_policy = Some(BackupPolicy::default());
        assert_eq!(
            p,
            serde_json::from_str::<SelectionPlan>(&serde_json::to_string(&p).unwrap()).unwrap()
        );
        let mut s = FailoverState::default();
        s.failed(&p, FailureKind::ModelUnavailable, &p.policy());
        assert_eq!(
            s,
            serde_json::from_str::<FailoverState>(&serde_json::to_string(&s).unwrap()).unwrap()
        );
    }
}

#[cfg(test)]
mod upstream_id_tests {
    #[test]
    fn upstream_ids_are_not_record_ids() {
        assert!(crate::platform_catalog::valid_model(
            "organization/model-name"
        ));
        assert!(!super::valid_id("organization/model-name"));
        for invalid in ["", "model\n", "model name", "model?token=x"] {
            assert!(!crate::platform_catalog::valid_model(invalid));
        }
    }
    #[test]
    fn record_ids_obey_ascii_and_length_limits() {
        let max = "a".repeat(128);
        assert!(super::valid_id(&max));
        assert!(!super::valid_id(&format!("{max}a")));
        assert!(!super::valid_id("model/unsafe"));
        assert!(!super::valid_id("modél"));
    }
}

/// A bridge route id as the client's `routes.json` names it: `[A-Za-z0-9_-]{1,64}`.
pub fn valid_route(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}
