//! Models endpoint policy and mutations. Root supplies authenticated identity and route extraction.
use super::{Api, ApiError};
use crate::account_catalog::ResolvedSource;
use crate::catalog_switch::{
    self, covers, label, payer_reader, refused_text, CatalogBlocked, READER_TEXT,
};
use crate::custom::Custom;
use crate::provider::ProviderId;
use crate::{model_selection::Catalog, runtime::Runtime, storage::RuntimeStorage};
use axum::{http::StatusCode, Json};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use webagent_access::Principal;
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApiKey {
    pub api_key: String,
    /// The address and format of the caller's own provider; left out, a replaced key keeps them.
    #[serde(default)]
    pub custom: Option<Custom>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Discovery {
    pub provider: Option<crate::provider::ProviderId>,
    pub api_key: Option<String>,
    pub connection_id: Option<String>,
    /// The address and format of the caller's own provider.
    #[serde(default)]
    pub custom: Option<Custom>,
}
pub async fn byo_credential_permission<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    caller: &Principal,
) -> Result<(), ApiError> {
    let tier = app
        .store
        .entitlement_tier(&caller.tier_id)
        .await?
        .ok_or_else(|| denied())?;
    if tier.model_policy.as_ref().is_some_and(|p| !p.allow_byo) {
        return Err(denied());
    }
    Ok(())
}
pub async fn response<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: &Value,
    agent: &str,
    catalog: &Catalog,
) -> Api {
    let rights = authority(app, identity, agent, false).await?;
    let caller = principal(app, identity).await?;
    let access = app.store.live_access(&caller.user_id, agent).await.ok();
    // Whoever manages the agent is offered every published local model to assign.
    let mut offered = catalog.clone();
    if rights["can_manage"] == true {
        app.store
            .with_local_sources(&caller.user_id, agent, &mut offered)
            .await?;
    }
    let catalog = &offered;
    let mut view = scoped(catalog, &caller.user_id, agent);
    let mut available = Vec::new();
    for entry in view.entries.values() {
        if !entry.allowed_agents.contains(agent)
            || !view
                .connections
                .get(&entry.connection_id)
                .is_some_and(|c| !c.revoked && c.allowed_agents.contains(agent))
            || (rights["can_manage"] != true
                && !catalog
                    .agent_models
                    .get(agent)
                    .is_some_and(|m| m.entry_ids.contains(&entry.id)))
        {
            continue;
        }
        let allowed = if let Some(pin) = catalog.platform_sources.get(&entry.id) {
            let source = crate::account_catalog::Source {
                origin: crate::account_catalog::Origin::Platform,
                entry_id: crate::account_catalog::platform_id(&pin.entry.id),
            };
            match app
                .store
                .resolve_account_model_source(&caller.user_id, &source)
                .await
            {
                Ok(ResolvedSource::Platform { entry, .. }) => access
                    .as_ref()
                    .is_none_or(|access| catalog_switch::offered(&access.owner_catalog, &entry)),
                Ok(ResolvedSource::Byo { .. }) => true,
                Err(_) => false,
            }
        } else {
            access
                .as_ref()
                .is_some_and(|a| a.model_allowed(&entry.upstream_model, &entry.owner_id))
        };
        if allowed {
            available.push(entry.id.clone());
        }
    }
    if rights["can_manage"] != true {
        view.entries.retain(|id, _| available.contains(id));
        view.connections
            .retain(|id, _| view.entries.values().any(|e| e.connection_id == *id));
        for c in view.connections.values_mut() {
            c.credential_ref.clear();
        }
        for a in view.agent_models.values_mut() {
            a.entry_ids.retain(|id| available.contains(id));
            a.efforts.retain(|id, _| available.contains(id));
            a.roles
                .retain(|_, r| r.is_none() || available.contains(&r.entry_id));
            a.aliases.retain(|id, _| available.contains(id));
            for aliases in a.aliases.values_mut() {
                aliases.retain(|id| available.contains(id));
            }
            a.aliases.retain(|_, aliases| !aliases.is_empty());
            a.compaction.retain(|id, _| available.contains(id));
        }
    }
    let adoptions = app
        .store
        .agent_model_adoptions(&caller.user_id, agent)
        .await?;
    // Why the payer cannot use the catalog models left out of `available_entries`. One for
    // administrators only says so in `health` instead.
    let mut catalog_label = None;
    if let Some(access) = &access {
        let refused = (!access.owner_catalog.included && access.payer_id == caller.user_id)
            .then_some(access.owner_catalog.reason)
            .flatten();
        if let Some(reason) = refused {
            let reader = payer_reader(&app.store.access(), &caller.user_id).await?;
            catalog_label = label(reason, reader);
        }
    }
    let closed = closed_entries(app, access.as_ref(), catalog).await?;
    // Models the owner's catalog switch refuses are not in the picker's ladder.
    let mut refused: std::collections::BTreeSet<String> = if access
        .as_ref()
        .is_some_and(|access| !access.owner_catalog.allowed)
    {
        catalog
            .platform_sources
            .iter()
            .filter(|(_, pin)| covers(&pin.entry.transport))
            .map(|(id, _)| id.clone())
            .collect()
    } else {
        std::collections::BTreeSet::new()
    };
    refused.extend(closed.iter().cloned());
    let mut health = app
        .store
        .health_view(catalog, Some(agent), &caller.user_id, false, &refused)
        .await?;
    // Catalog credit or plan refusal is not model health: no record, no Clear, no notice.
    if access
        .as_ref()
        .is_some_and(|access| !access.owner_catalog.allowed)
    {
        if let Some(map) = health.as_object_mut() {
            for (id, status) in map.iter_mut() {
                if catalog
                    .platform_sources
                    .get(id)
                    .is_some_and(|pin| covers(&pin.entry.transport))
                {
                    status["active"] = json!(false);
                    status["credit"] = json!(true);
                    status["reason"] = json!("catalog_credit");
                    status["can_clear"] = json!(false);
                    status["backup_in_use"] = Value::Null;
                }
            }
        }
    }
    // Nor is a model for administrators only: its owner can't pay for it, whatever their balance.
    for id in &closed {
        if let Some(status) = health.get_mut(id) {
            status["active"] = json!(false);
            status["credit"] = json!(true);
            status["reason"] = json!("administrators_only");
            status["can_clear"] = json!(false);
            status["backup_in_use"] = Value::Null;
        }
    }
    let custom = own_providers(app, &caller.user_id, catalog).await?;
    Ok(Json(
        json!({"adoptions":adoptions,"catalog_label":catalog_label,"catalog":view,"caller_id":caller.user_id,"can_manage":rights["can_manage"],"health":health,
        "can_create_agent":caller.role != webagent_access::Role::Guest,"agent_owner_id":rights["owner_id"],
        "available_entries":available,"custom":custom}),
    ))
}
/// The catalog models of `catalog` that are closed to the payer behind `access`, as they are
/// published now ([`catalog_switch::closed`]).
pub(super) async fn closed_entries<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    access: Option<&webagent_access::authority::LiveAccess>,
    catalog: &Catalog,
) -> anyhow::Result<std::collections::BTreeSet<String>> {
    let mut found = std::collections::BTreeSet::new();
    let roster = app.store.platform_roster().await?;
    let published = roster.as_ref().and_then(|roster| roster.published());
    if let (Some(access), Some(published)) = (access, published) {
        for (id, pin) in &catalog.platform_sources {
            let entry = published.entries.get(&pin.entry.id);
            if entry.is_some_and(|e| catalog_switch::closed(&access.owner_catalog, e)) {
                found.insert(id.clone());
            }
        }
    }
    Ok(found)
}
pub fn scoped(catalog: &Catalog, caller: &str, agent: &str) -> Catalog {
    let mut view = catalog.clone();
    view.connections
        .retain(|_, c| c.owner_id == caller || c.allowed_agents.contains(agent));
    view.entries.retain(|_, e| {
        e.owner_id == caller
            || (e.allowed_agents.contains(agent) && view.connections.contains_key(&e.connection_id))
    });
    view.connections.retain(|id, c| {
        c.owner_id == caller || view.entries.values().any(|e| e.connection_id == *id)
    });
    for c in view
        .connections
        .values_mut()
        .filter(|c| c.owner_id != caller)
    {
        c.allowed_agents.retain(|id| id == agent);
    }
    for e in view.entries.values_mut().filter(|e| e.owner_id != caller) {
        e.allowed_agents.retain(|id| id == agent);
    }
    view.platform_sources
        .retain(|id, _| view.entries.contains_key(id));
    view.agent_models.retain(|id, _| id == agent);
    view
}
pub async fn authority<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: &Value,
    agent: &str,
    write: bool,
) -> Result<Value, ApiError> {
    let caller = principal(app, identity).await?;
    let value = app
        .store
        .agent_authority(&caller.user_id, agent)
        .await
        .map_err(|_| denied())?;
    if write {
        if value["can_manage"] != true {
            return Err(denied());
        }
    } else if value["can_manage"] != true
        && !app
            .store
            .live_access(&caller.user_id, agent)
            .await
            .is_ok_and(|access| access.admitted())
    {
        return Err(denied());
    }
    Ok(value)
}
pub fn selected(params: &HashMap<String, String>) -> &str {
    params
        .get("agent_id")
        .map(String::as_str)
        .unwrap_or("shared_default")
}
pub async fn principal<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: &Value,
) -> Result<Principal, ApiError> {
    let account = app
        .store
        .account_by_id(identity["_user_id"].as_str().unwrap_or(""))
        .await?
        .ok_or_else(|| denied())?;
    let value = Principal::from_account(&account)?;
    if !value.active() {
        return Err(denied());
    }
    Ok(value)
}
pub async fn read<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    params: HashMap<String, String>,
) -> Api {
    let agent = selected(&params);
    // The Models page is operator-only; chat picks models through the session.
    authority(&app, &identity, agent, true).await?;
    response(
        &app,
        &identity,
        agent,
        &app.store.agent_model_catalog(agent).await?,
    )
    .await
}
pub async fn save<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    params: HashMap<String, String>,
    input: Catalog,
    owned_clients: &std::collections::BTreeSet<String>,
) -> Api {
    let agent = selected(&params);
    let saved = save_catalog(app, &identity, agent, input, owned_clients).await?;
    response(app, &identity, agent, &saved).await
}
/// The catalog as the Model page shows it to a manager of `agent` and accepts it back: the
/// caller's scoped view, with the published local and catalog models it is offered.
pub async fn manager_view<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: &Value,
    agent: &str,
) -> Result<Catalog, ApiError> {
    authority(app, identity, agent, true).await?;
    let caller = principal(app, identity).await?;
    let mut offered = app.store.agent_model_catalog(agent).await?;
    app.store
        .with_local_sources(&caller.user_id, agent, &mut offered)
        .await?;
    Ok(scoped(&offered, &caller.user_id, agent))
}
/// Merge a manager's edited catalog view (`input`, as `manager_view` showed it) into the
/// stored catalog under every ownership, grant, tier and revision rule, and save it.
/// `owned_clients` are the caller's own paired bridge clients (see `check_own_rows`).
pub async fn save_catalog<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: &Value,
    agent: &str,
    input: Catalog,
    owned_clients: &std::collections::BTreeSet<String>,
) -> Result<Catalog, ApiError> {
    let _guard = app.gate.lock().await;
    let rights = authority(app, identity, agent, true).await?;
    let caller = principal(app, identity).await?;
    // Only the agent's owner adds or changes its models (owner decision 2026-12-04); the
    // partition saved is theirs, and every record in it must be theirs or the catalog's.
    if rights["owner_id"].as_str() != Some(caller.user_id.as_str()) {
        return Err(denied());
    }
    let stored = app.store.agent_model_catalog(agent).await?;
    let access = app
        .store
        .live_access(&caller.user_id, agent)
        .await
        .map_err(|_| denied())?;
    // The published local models this page was offered and sent back count as adopted.
    let mut old = stored.clone();
    app.store
        .with_local_sources(&caller.user_id, agent, &mut old)
        .await?;
    let sent = |id: &str| input.entries.contains_key(id);
    crate::account_catalog::drop_local_sources(&stored, &mut old, agent, sent);
    if old.revision != input.revision {
        return Err(super::conflict(
            "Model catalog revision changed; reload before saving",
        ));
    }
    let view = scoped(&old, &caller.user_id, agent);
    if input.platform_sources != view.platform_sources {
        return Err(super::bad("Platform provenance is server controlled"));
    }
    if input
        .entries
        .keys()
        .chain(input.connections.keys())
        .any(|id| {
            id.starts_with("platform:")
                && !view.entries.contains_key(id)
                && !view.connections.contains_key(id)
        })
    {
        return Err(denied());
    }
    let mut next = old.clone();
    // Shared records are read-only to recipients, even to installation administrators.
    macro_rules! merge {
        ($field:ident) => {
            for (id, record) in &view.$field {
                if !input.$field.contains_key(id) {
                    return Err(super::bad(
                        "Revoke or unlink records explicitly; deletion is not supported",
                    ));
                }
                if record.owner_id != caller.user_id && input.$field.get(id) != Some(record) {
                    return Err(denied());
                }
            }
            for (id, record) in &input.$field {
                if let Some(previous) = old.$field.get(id) {
                    if !view.$field.contains_key(id) {
                        return Err(denied());
                    }
                    if previous.owner_id != caller.user_id {
                        continue;
                    }
                    if record.owner_id != previous.owner_id {
                        return Err(denied());
                    }
                } else if record.owner_id != caller.user_id {
                    return Err(denied());
                }
                for grant in &record.allowed_agents {
                    app.store
                        .for_agent(grant)
                        .await
                        .map_err(|_| super::bad("Grant agent does not exist"))?;
                }
                next.$field.insert(id.clone(), record.clone());
            }
        };
    }
    // The test model answers on the server for anyone its agent serves: administrators only.
    // Compared with the caller's view, so an administrator's test model granted to the agent
    // comes back unchanged in its scoped form.
    if !caller.administrator()
        && input.connections.iter().any(|(id, c)| {
            c.transport.provider_id() == crate::provider::ProviderId::Loadtest
                && view.connections.get(id) != Some(c)
        })
    {
        return Err(denied());
    }
    merge!(connections);
    merge!(entries);
    check_own_rows(app, &caller, &old, &mut next, owned_clients).await?;
    if input.agent_models.keys().any(|id| id != agent) {
        return Err(denied());
    }
    if let Some(models) = input.agent_models.get(agent) {
        if models.owner_id != rights["owner_id"].as_str().unwrap_or("") || models.agent_id != agent
        {
            return Err(denied());
        }
        let previous = old.agent_models.get(agent);
        let mut new_uses = std::collections::BTreeSet::new();
        for id in &models.entry_ids {
            if previous.is_none_or(|r| !r.entry_ids.contains(id)) {
                new_uses.insert(id);
            }
        }
        for (role, appointment) in &models.roles {
            if !appointment.is_none()
                && previous.and_then(|r| r.roles.get(role)) != Some(appointment)
            {
                new_uses.insert(&appointment.entry_id);
            }
        }
        let roster = app.store.platform_roster().await?;
        let published = roster.as_ref().and_then(|roster| roster.published());
        // The owner's catalog switch also covers a model newly set for a mode or as a backup.
        // What is already saved stays, and works again when the switch does.
        let new_modes = models
            .mode_models
            .iter()
            .filter(|(mode, id)| previous.and_then(|r| r.mode_models.get(*mode)) != Some(*id))
            .map(|(_, id)| id);
        let new_backups = models.aliases.iter().flat_map(|(model, backups)| {
            let known = previous.and_then(|r| r.aliases.get(model));
            backups
                .iter()
                .filter(move |id| known.is_none_or(|known| !known.contains(id)))
        });
        // As published now; one that is gone is judged as the agent took it over.
        let refused = new_uses
            .iter()
            .copied()
            .chain(new_modes)
            .chain(new_backups)
            .filter_map(|id| old.platform_sources.get(id))
            .map(|pin| {
                published
                    .and_then(|p| p.entries.get(&pin.entry.id))
                    .unwrap_or(&pin.entry)
            })
            .find(|entry| !catalog_switch::offered(&access.owner_catalog, entry));
        if let Some(entry) = refused {
            let blocked = CatalogBlocked::of_entry(&access, entry).map(CatalogBlocked::error);
            let sentence = match &blocked {
                Some(error) => refused_text(&app.store.access(), error).await,
                None => None,
            };
            return Err(super::bad(sentence.unwrap_or(READER_TEXT)));
        }
        for id in new_uses {
            if let Some(pin) = old.platform_sources.get(id) {
                app.store
                    .resolve_account_model_source(
                        &caller.user_id,
                        &crate::account_catalog::Source {
                            origin: crate::account_catalog::Origin::Platform,
                            entry_id: crate::account_catalog::platform_id(&pin.entry.id),
                        },
                    )
                    .await
                    .map_err(|_| denied())?;
            } else {
                let entry = next
                    .entries
                    .get(id)
                    .ok_or_else(|| super::bad("Role entry missing"))?;
                // The agent's owner pays: its tier decides, whoever edits the roster.
                if !access.owner_tier_allows_model(&entry.upstream_model, &entry.owner_id) {
                    return Err(denied());
                }
            }
        }
        next.agent_models.insert(agent.to_owned(), models.clone());
    } else if view.agent_models.contains_key(agent) {
        return Err(super::bad("Clear roles explicitly"));
    }
    // Keep only the offered local and catalog models the saved roster uses.
    let roster = next.agent_models.get(agent).cloned();
    let used = |id: &str| crate::account_catalog::roster_uses(roster.as_ref(), id);
    crate::account_catalog::drop_local_sources(&stored, &mut next, agent, used);
    let saved = app
        .store
        .save_owner_catalog(&caller.user_id, &next, input.revision)
        .await
        .map_err(|error| {
            // Name the check that failed when it is a fixed refusal (#435); anything else
            // stays the general answer.
            match crate::model_selection::refusal_reason(&error) {
                Some(reason) => super::bad(&format!("Catalog update rejected: {reason}")),
                None => {
                    super::bad("Catalog update rejected: check roster, roles, grants and revisions")
                }
            }
        })?;
    Ok(saved)
}
/// The rules every write of the caller's own connections and entries obeys, whichever page
/// saves them (Account > My models or an agent's Model page): server-controlled credential
/// references and transports, entries only on the caller's own connections within their
/// grants, bridge models only on the caller's own paired clients, and the caller's tier.
/// `old` is the stored partition, `next` the one about to be saved.
async fn check_own_rows<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    caller: &Principal,
    old: &Catalog,
    next: &mut Catalog,
    owned_clients: &std::collections::BTreeSet<String>,
) -> Result<(), ApiError> {
    for (id, connection) in &mut next.connections {
        if let Some(previous) = old.connections.get(id) {
            if connection.credential_ref != previous.credential_ref
                || connection.transport != previous.transport
            {
                return Err(super::bad(
                    "Credential references and provider transport are server controlled",
                ));
            }
        } else {
            if connection.transport != ProviderId::CUSTOM
                && crate::provider::key_host(connection.transport).is_err()
            {
                return Err(super::bad("This provider has no usable settings file"));
            }
            // Client-supplied references must never select another tenant's stored credential.
            connection.credential_ref =
                format!("provider_credential:{}", uuid::Uuid::new_v4().to_string());
        }
    }
    for (id, entry) in &next.entries {
        if old.entries.get(id) == Some(entry) || entry.owner_id != caller.user_id {
            continue;
        }
        let connection = next
            .connections
            .get(&entry.connection_id)
            .ok_or_else(|| super::bad("Connection missing"))?;
        if connection.owner_id != caller.user_id {
            return Err(denied());
        }
        if !entry.allowed_agents.is_subset(&connection.allowed_agents) {
            return Err(super::bad("Entry grants exceed connection grants"));
        }
        // A bridge model answers only through a client the caller paired themselves.
        if entry
            .bridge_clients
            .iter()
            .any(|c| !owned_clients.contains(c))
        {
            return Err(denied());
        }
    }
    // BYO-POLICY: the existing editor is not an alternate quota/permission lane.
    let tier = app
        .store
        .entitlement_tier(&caller.tier_id)
        .await?
        .ok_or_else(|| denied())?;
    let previous_count = old
        .entries
        .values()
        .filter(|e| e.owner_id == caller.user_id)
        .count();
    let next_count = next
        .entries
        .values()
        .filter(|e| e.owner_id == caller.user_id)
        .count();
    if !tier.allows_byo_growth(previous_count, next_count) {
        return Err(denied());
    }
    for (id, entry) in &next.entries {
        if entry.owner_id != caller.user_id {
            continue;
        }
        let increased_use = old.entries.get(id).is_none_or(|previous| {
            entry.upstream_model != previous.upstream_model
                || entry.connection_id != previous.connection_id
                || !entry.allowed_agents.is_subset(&previous.allowed_agents)
        });
        // The caller's own connected models, whatever their name (owners pay their provider).
        if increased_use && !tier.allows_own_models() {
            return Err(denied());
        }
    }
    Ok(())
}
/// The caller's own models as Account > My models edits them: `{revision, connections,
/// entries}`. Connections carry no credential reference; `stored_credentials` lists the
/// connections with a saved key or sign-in.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OwnModels {
    pub revision: u64,
    #[serde(default)]
    pub connections: BTreeMap<String, crate::model_selection::Connection>,
    #[serde(default)]
    pub entries: BTreeMap<String, crate::model_selection::ModelEntry>,
}
fn own_record(catalog: &Catalog, owner: &str, id: &str, record_owner: &str) -> bool {
    record_owner == owner
        && !id.starts_with("platform:")
        && !catalog.platform_sources.contains_key(id)
}
/// `GET /models/me/models`: the caller's own connections and entries, no secrets.
pub async fn own_models<C: RuntimeStorage>(app: &Runtime<'_, C>, identity: Value) -> Api {
    let caller = principal(app, &identity).await?;
    let catalog = app.store.model_catalog_of(&caller.user_id).await?;
    let db = app.store.user_models(&caller.user_id).await?;
    let mut connections = BTreeMap::new();
    let mut stored = Vec::new();
    for (id, c) in &catalog.connections {
        if !own_record(&catalog, &caller.user_id, id, &c.owner_id) {
            continue;
        }
        if !c.credential_ref.is_empty() && db.get(&c.credential_ref).await?.is_some() {
            stored.push(id.clone());
        }
        let mut c = c.clone();
        c.credential_ref.clear();
        connections.insert(id.clone(), c);
    }
    let entries: BTreeMap<_, _> = catalog
        .entries
        .iter()
        .filter(|(id, e)| own_record(&catalog, &caller.user_id, id, &e.owner_id))
        .collect();
    let refused = std::collections::BTreeSet::new();
    let health = app
        .store
        .health_view(&catalog, None, &caller.user_id, false, &refused)
        .await?;
    let custom = own_providers(app, &caller.user_id, &catalog).await?;
    Ok(Json(
        json!({"owner_id":caller.user_id,"revision":catalog.revision,
        "connections":connections,"entries":entries,"stored_credentials":stored,"custom":custom,"health":health}),
    ))
}
/// The address, format and "Not tested" mark of each provider `owner` described themselves, by
/// connection. Only `owner` may see them.
async fn own_providers<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    owner: &str,
    catalog: &Catalog,
) -> anyhow::Result<BTreeMap<String, Value>> {
    let mut found = BTreeMap::new();
    for (id, connection) in &catalog.connections {
        if connection.transport != ProviderId::CUSTOM
            || connection.owner_id != owner
            || connection.credential_ref.is_empty()
        {
            continue;
        }
        let db = app.store.user_models(owner).await?;
        let document = db.get(&connection.credential_ref).await?;
        if let Some(own) = document.as_ref().and_then(Custom::saved) {
            let untested = own.untested(&db).await?;
            found.insert(
                id.clone(),
                json!({"base_url":own.base_url,"api_style":own.api_style,"untested":untested}),
            );
        }
    }
    Ok(found)
}
/// `old` with the caller's own rows replaced by `input` (removed entries leave every roster).
async fn own_next<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    caller: &Principal,
    old: &Catalog,
    input: &OwnModels,
    owned_clients: &std::collections::BTreeSet<String>,
) -> Result<Catalog, ApiError> {
    let me = caller.user_id.as_str();
    let mut next = old.clone();
    next.connections
        .retain(|id, c| !own_record(old, me, id, &c.owner_id));
    next.entries
        .retain(|id, e| !own_record(old, me, id, &e.owner_id));
    for (id, c) in &input.connections {
        let mut c = c.clone();
        if let Some(previous) = old.connections.get(id) {
            if !own_record(old, me, id, &previous.owner_id) {
                return Err(denied());
            }
            // The page never sees the reference; the stored one stays.
            c.credential_ref = previous.credential_ref.clone();
        }
        next.connections.insert(id.clone(), c);
    }
    for (id, e) in &input.entries {
        if old
            .entries
            .get(id)
            .is_some_and(|p| !own_record(old, me, id, &p.owner_id))
        {
            return Err(denied());
        }
        next.entries.insert(id.clone(), e.clone());
    }
    for roster in next.agent_models.values_mut() {
        roster.entry_ids.retain(|id| next.entries.contains_key(id));
        roster.efforts.retain(|id, _| next.entries.contains_key(id));
        roster
            .roles
            .retain(|_, role| next.entries.contains_key(&role.entry_id));
        roster.prune_references();
    }
    if next
        .entries
        .values()
        .any(|e| !next.connections.contains_key(&e.connection_id))
    {
        return Err(super::bad("A model's connection is missing"));
    }
    for (id, c) in &next.connections {
        if c.owner_id == me
            && c.transport.provider_id() == crate::provider::ProviderId::Loadtest
            && old.connections.get(id) != Some(c)
            && !caller.administrator()
        {
            return Err(denied());
        }
    }
    for grant in input
        .connections
        .values()
        .flat_map(|c| &c.allowed_agents)
        .chain(input.entries.values().flat_map(|e| &e.allowed_agents))
    {
        app.store
            .for_agent(grant)
            .await
            .map_err(|_| super::bad("Grant agent does not exist"))?;
    }
    check_own_rows(app, caller, old, &mut next, owned_clients).await?;
    next.validate().map_err(|_| {
        super::bad("Model rows invalid: check providers, models, routes and grants")
    })?;
    Ok(next)
}
/// `PUT /models/me/models`: save the caller's own connections and entries, optimistic on the
/// partition revision. Every record must be the caller's; an entry left out is deleted and leaves
/// every roster of the caller's agents (as `DELETE /models/me/catalog/entries/{id}`).
pub async fn save_own_models<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    input: OwnModels,
    owned_clients: &std::collections::BTreeSet<String>,
) -> Api {
    let caller = principal(app, &identity).await?;
    let me = caller.user_id.clone();
    if input
        .connections
        .iter()
        .map(|(id, c)| (id, &c.id, &c.owner_id))
        .chain(input.entries.iter().map(|(id, e)| (id, &e.id, &e.owner_id)))
        .any(|(key, id, owner)| key != id || owner != &me || key.starts_with("platform:"))
    {
        return Err(denied());
    }
    let _guard = app.gate.lock().await;
    let mut old = app.store.model_catalog_of(&me).await?;
    if old.revision != input.revision {
        return Err(super::conflict(
            "Model catalog revision changed; reload before saving",
        ));
    }
    // Check the whole change before anything is written.
    own_next(app, &caller, &old, &input, owned_clients).await?;
    let removed: Vec<String> = old
        .entries
        .iter()
        .filter(|(id, e)| {
            own_record(&old, &me, id, &e.owner_id) && !input.entries.contains_key(*id)
        })
        .map(|(id, _)| id.clone())
        .collect();
    let dropped: Vec<String> = old
        .connections
        .iter()
        .filter(|(id, c)| {
            own_record(&old, &me, id, &c.owner_id) && !input.connections.contains_key(*id)
        })
        .map(|(_, c)| c.credential_ref.clone())
        .collect();
    if !removed.is_empty() {
        // The existing delete also clears adoptions and account preferences naming the model.
        for id in &removed {
            app.store
                .delete_byo_entry(&me, &format!("byo:{id}"))
                .await
                .map_err(|_| super::bad("Model could not be removed"))?;
        }
        old = app.store.model_catalog_of(&me).await?;
    }
    let next = own_next(app, &caller, &old, &input, owned_clients).await?;
    let revision = old.revision;
    app.store
        .save_owner_catalog(&me, &Catalog { revision, ..next }, revision)
        .await
        .map_err(|_| super::bad("Model update rejected: check rows, grants and revisions"))?;
    let db = app.store.user_models(&me).await?;
    for reference in dropped.iter().filter(|r| !r.is_empty()) {
        db.delete(reference).await?;
    }
    own_models(app, identity).await
}
/// `DELETE /models/me/connections/{id}/key`: forget the saved key or sign-in of one of the
/// caller's own connections (its models stay, unusable until a new one is saved).
pub async fn connection_key_delete<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    id: String,
) -> Api {
    let caller = principal(app, &identity).await?;
    let _guard = app.gate.lock().await;
    let mut catalog = app.store.model_catalog_of(&caller.user_id).await?;
    let connection = catalog
        .connections
        .get_mut(&id)
        .filter(|c| c.owner_id == caller.user_id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Connection not found".into()))?;
    let old_reference = std::mem::replace(
        &mut connection.credential_ref,
        format!("provider_credential:{}", uuid::Uuid::new_v4()),
    );
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await?;
    app.store
        .user_models(&caller.user_id)
        .await?
        .delete(&old_reference)
        .await?;
    Ok(Json(json!({"deleted":true})))
}
pub async fn connection_status<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    id: String,
    params: HashMap<String, String>,
) -> Api {
    let caller = principal(&app, &identity).await?;
    let agent = selected(&params);
    let rights = authority(&app, &identity, agent, false).await?;
    // The agent owner's partition: only their connections can serve this agent.
    let catalog = app.store.agent_model_catalog(agent).await?;
    let connection = catalog
        .connections
        .get(&id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Connection not found".into()))?;
    if connection.owner_id != caller.user_id
        && (!connection.allowed_agents.contains(agent)
            || !catalog
                .entries
                .values()
                .any(|e| e.connection_id == id && e.allowed_agents.contains(agent)))
    {
        return Err(denied());
    }
    if rights["can_manage"] != true {
        let access = app
            .store
            .live_access(&caller.user_id, agent)
            .await
            .map_err(|_| denied())?;
        let visible = !connection.revoked
            && connection.allowed_agents.contains(agent)
            && catalog.agent_models.get(agent).is_some_and(|models| {
                models.entry_ids.iter().any(|entry_id| {
                    catalog.entries.get(entry_id).is_some_and(|entry| {
                        entry.connection_id == id
                            && entry.allowed_agents.contains(agent)
                            && access.model_allowed(&entry.upstream_model, &entry.owner_id)
                    })
                })
            });
        if !visible {
            return Err(denied());
        }
    }
    let credential = if connection.revoked {
        None
    } else {
        app.store
            .user_models(&catalog.owner_id)
            .await?
            .get(&connection.credential_ref)
            .await?
    };
    let connected = credential.is_some();
    // The subscription identity comes from the saved provider token and is visible only to its owner.
    let account_email = if connection.owner_id == caller.user_id
        && connection.transport == crate::model_selection::Transport::OpenaiSubscription
    {
        credential
            .as_ref()
            .and_then(|value| value["email"].as_str())
    } else {
        None
    };
    let login = app.login.read().await;
    let authorization = login
        .as_ref()
        .filter(|v| connection.owner_id == caller.user_id && v["connection_id"] == id)
        .map(|v| {
            json!({
        "status":v["status"],"verification_url":v["verification_url"],"user_code":v["user_code"]})
        });
    Ok(Json(json!({"id":id,"revoked":connection.revoked,
        "connected":connected,"account_email":account_email,"authorization":authorization})))
}
pub async fn pending_subscription_authorization<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    params: HashMap<String, String>,
) -> Api {
    let caller = principal(&app, &identity).await?;
    let agent = selected(&params);
    authority(&app, &identity, agent, true).await?;
    let login = app.login.read().await;
    let Some(pending) = login.as_ref().filter(|v| v["status"] == "pending") else {
        return Ok(Json(json!({"pending":false})));
    };
    let Some(id) = pending["connection_id"].as_str() else {
        return Ok(Json(json!({"pending":false})));
    };
    let catalog = app.store.model_catalog_of(&caller.user_id).await?;
    let visible = catalog.connections.get(id).is_some_and(|c| {
        c.owner_id == caller.user_id
            && c.allowed_agents.contains(agent)
            && !c.revoked
            && c.transport == crate::model_selection::Transport::OpenaiSubscription
    });
    if !visible {
        return Ok(Json(json!({"pending":false})));
    }
    Ok(Json(json!({"pending":true,"connection_id":id,
        "verification_url":pending["verification_url"],"user_code":pending["user_code"],
        "expires_at":pending["expires_at"]})))
}
pub async fn subscription_models<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    id: String,
    params: HashMap<String, String>,
    discovery: &impl crate::discovery::ModelDiscovery,
) -> Api {
    let caller = principal(&app, &identity).await?;
    let agent = selected(&params);
    authority(&app, &identity, agent, true).await?;
    let catalog = app.store.model_catalog_of(&caller.user_id).await?;
    let connection = catalog
        .connections
        .get(&id)
        .filter(|c| {
            c.owner_id == caller.user_id
                && c.allowed_agents.contains(agent)
                && !c.revoked
                && c.transport == crate::model_selection::Transport::OpenaiSubscription
        })
        .ok_or_else(denied)?;
    let tokens = app
        .tokens_at(&caller.user_id, &connection.credential_ref)
        .await
        .map_err(|_| {
            ApiError(
                StatusCode::PRECONDITION_REQUIRED,
                "Connect ChatGPT to list models".into(),
            )
        })?;
    Ok(Json(
        app.provider
            .subscription_models(&tokens, discovery)
            .await
            .map_err(|_| {
                ApiError(
                    StatusCode::BAD_GATEWAY,
                    "Subscription model catalog unavailable".into(),
                )
            })?,
    ))
}
pub async fn connection_authorize<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    id: String,
) -> Api {
    let caller = principal(&app, &identity).await?;
    let _guard = app.gate.lock().await;
    let mut catalog = app.store.model_catalog_of(&caller.user_id).await?;
    let connection = catalog
        .connections
        .get_mut(&id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Connection not found".into()))?;
    if connection.owner_id != caller.user_id {
        return Err(denied());
    }
    byo_credential_permission(&app, &caller).await?;
    if connection.revoked {
        return Err(super::conflict("Connection is revoked"));
    }
    if connection.transport != crate::model_selection::Transport::OpenaiSubscription {
        return Err(super::bad(
            "This provider uses an API key, not device authorization",
        ));
    }
    if let Some(pending) = app
        .login
        .read()
        .await
        .as_ref()
        .filter(|v| v["status"] == "pending")
    {
        if pending["connection_id"] == id {
            return Ok(Json(
                json!({"verification_url":pending["verification_url"],"user_code":pending["user_code"]}),
            ));
        }
        return Err(super::conflict(
            "Authorization is pending for another connection. Reset it before retrying",
        ));
    }
    // A failed device-start request must not disconnect the credential already
    // attached to this connection. The gate keeps polling from publishing until
    // the new reference has been committed.
    let reference = format!("provider_credential:{}", uuid::Uuid::new_v4().to_string());
    let started = app
        .provider_start_for(reference.clone(), Some(id.clone()))
        .await?;
    catalog
        .connections
        .get_mut(&id)
        .expect("connection checked above")
        .credential_ref = reference;
    if let Err(error) = app
        .store
        .save_model_catalog(&catalog, catalog.revision)
        .await
    {
        let mut login = app.login.write().await;
        if login.as_ref().is_some_and(|v| v["connection_id"] == id) {
            *login = None;
        }
        return Err(error.into());
    }
    Ok(started)
}
pub async fn connection_authorization_reset<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    id: String,
) -> Api {
    let caller = principal(&app, &identity).await?;
    let catalog = app.store.model_catalog_of(&caller.user_id).await?;
    let connection = catalog
        .connections
        .get(&id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Connection not found".into()))?;
    if connection.owner_id != caller.user_id {
        return Err(denied());
    }
    let mut login = app.login.write().await;
    if login.as_ref().is_some_and(|v| v["connection_id"] == id) {
        *login = None;
    }
    Ok(Json(json!({"reset":true})))
}
pub async fn subscription_credentials_reset<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    params: HashMap<String, String>,
) -> Api {
    let caller = principal(&app, &identity).await?;
    let agent = selected(&params);
    authority(&app, &identity, agent, true).await?;
    let _guard = app.gate.lock().await;
    let mut catalog = app.store.model_catalog_of(&caller.user_id).await?;
    let mut ids = std::collections::BTreeSet::new();
    if let Some(roster) = catalog.agent_models.get(agent) {
        for entry_id in &roster.entry_ids {
            if let Some(entry) = catalog.entries.get(entry_id) {
                ids.insert(entry.connection_id.clone());
            }
        }
    }
    let pending_id = app
        .login
        .read()
        .await
        .as_ref()
        .and_then(|v| v["connection_id"].as_str().map(str::to_owned));
    let cancel_owned_pending = pending_id.as_ref().is_some_and(|id| {
        catalog.connections.get(id).is_some_and(|c| {
            c.owner_id == caller.user_id
                && c.transport == crate::model_selection::Transport::OpenaiSubscription
        })
    });
    if let Some(id) = pending_id.as_ref() {
        if catalog
            .connections
            .get(id)
            .is_some_and(|c| c.allowed_agents.contains(agent))
        {
            ids.insert(id.clone());
        }
    }
    ids.retain(|id| {
        catalog.connections.get(id).is_some_and(|c| {
            c.owner_id == caller.user_id
                && c.allowed_agents.contains(agent)
                && !c.revoked
                && c.transport == crate::model_selection::Transport::OpenaiSubscription
        })
    });
    for id in &ids {
        catalog
            .connections
            .get_mut(id)
            .expect("connection checked above")
            .credential_ref = format!("provider_credential:{}", uuid::Uuid::new_v4().to_string());
    }
    if !ids.is_empty() {
        app.store
            .save_model_catalog(&catalog, catalog.revision)
            .await?;
    }
    let mut login = app.login.write().await;
    if cancel_owned_pending {
        *login = None;
    }
    Ok(Json(json!({"reset":true,"connection_ids":ids})))
}
pub async fn connection_key<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    id: String,
    body: ApiKey,
) -> Api {
    let caller = principal(&app, &identity).await?;
    if body.api_key.len() < 8
        || body.api_key.len() > 512
        || !body.api_key.bytes().all(|b| b.is_ascii_graphic())
    {
        return Err(super::bad(
            "Invalid API key: use 8–512 printable non-space characters",
        ));
    }
    let _guard = app.gate.lock().await;
    let mut catalog = app.store.model_catalog_of(&caller.user_id).await?;
    let connection = catalog
        .connections
        .get_mut(&id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Connection not found".into()))?;
    if connection.owner_id != caller.user_id {
        return Err(denied());
    }
    byo_credential_permission(&app, &caller).await?;
    if connection.revoked {
        return Err(super::conflict("Connection is revoked"));
    }
    if !connection.transport.uses_api_key() {
        return Err(super::bad("This connection does not use an API key"));
    }
    // A bridge model joins its provider's shared link; the browser's value is not used.
    let provider = connection.transport.provider_id();
    if provider == crate::provider::ProviderId::Loadtest && !caller.administrator() {
        return Err(denied());
    }
    let api_key = if provider.is_bridge() {
        bridge_provider_secret(&app, &caller.user_id, provider).await?
    } else {
        body.api_key
    };
    let document = replaced(app, &caller.user_id, connection, &api_key, body.custom).await?;
    let reference = format!("provider_credential:{}", uuid::Uuid::new_v4().to_string());
    // Store the secret only in the encrypted credential plane. No key in catalog/events.
    app.store
        .user_models(&caller.user_id)
        .await?
        .put(&reference, &document)
        .await?;
    let old_reference = std::mem::replace(&mut connection.credential_ref, reference);
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await?;
    forget_replaced(app, &caller.user_id, &catalog, &old_reference).await?;
    Ok(Json(json!({"saved":true})))
}
/// The document to save for a key the caller entered; refused for a provider that has no usable
/// settings file, so a mistyped provider never holds a key.
fn keyed(provider: ProviderId, api_key: &str, custom: Option<Custom>) -> Result<Value, ApiError> {
    match (provider == ProviderId::CUSTOM, custom) {
        (true, Some(custom)) => Ok(usable_custom(custom)?.keyed(api_key)),
        (true, None) => Err(super::bad("Enter the provider's base URL and API style")),
        (false, Some(_)) => Err(super::bad("Only a Custom provider takes an address")),
        (false, None) => crate::provider::keyed(provider, api_key)
            .map_err(|_| super::bad("This provider has no usable settings file")),
    }
}
/// `custom` with its address checked, or what is wrong with it.
pub(super) fn usable_custom(custom: Custom) -> Result<Custom, ApiError> {
    custom.checked().ok_or_else(|| {
        super::bad("Invalid base URL: use a public HTTPS address with a name, such as https://api.example.com/v1")
    })
}
/// The document for a key entered for a saved connection. A key alone for the owner's own
/// provider keeps the address and format of the key it replaces.
async fn replaced<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    owner: &str,
    connection: &crate::model_selection::Connection,
    api_key: &str,
    custom: Option<Custom>,
) -> Result<Value, ApiError> {
    let custom = if connection.transport == ProviderId::CUSTOM && custom.is_none() {
        let db = app.store.user_models(owner).await?;
        let current = db.get(&connection.credential_ref).await?;
        current.as_ref().and_then(Custom::saved)
    } else {
        custom
    };
    keyed(connection.transport, api_key, custom)
}
/// Delete a replaced credential document unless another connection still names it.
async fn forget_replaced<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    owner: &str,
    catalog: &Catalog,
    reference: &str,
) -> Result<(), ApiError> {
    if reference.is_empty()
        || catalog
            .connections
            .values()
            .any(|c| c.credential_ref == reference)
    {
        return Ok(());
    }
    app.store
        .user_models(owner)
        .await?
        .delete(reference)
        .await?;
    Ok(())
}
/// Seal a replacement API key for one of the caller's own connections under a new credential
/// reference and return that reference. The connection is not changed: the key waits in its
/// sealed store until [`swap_connection_key`] makes it live (Model page Publish). Same checks
/// as `connection_key`; bridge connections are refused (they use the paired computer).
pub async fn stage_connection_key<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: &Value,
    id: &str,
    api_key: String,
    custom: Option<Custom>,
) -> Result<String, ApiError> {
    let caller = principal(app, identity).await?;
    if api_key.len() < 8 || api_key.len() > 512 || !api_key.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(super::bad(
            "Invalid API key: use 8–512 printable non-space characters",
        ));
    }
    let catalog = app.store.model_catalog_of(&caller.user_id).await?;
    let connection = catalog
        .connections
        .get(id)
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Connection not found".into()))?;
    if connection.owner_id != caller.user_id {
        return Err(denied());
    }
    byo_credential_permission(app, &caller).await?;
    if connection.revoked {
        return Err(super::conflict("Connection is revoked"));
    }
    let provider = connection.transport.provider_id();
    if provider.is_bridge() {
        return Err(super::bad(
            "Bridge models use the paired computer, not a key",
        ));
    }
    if !connection.transport.uses_api_key() {
        return Err(super::bad("This connection does not use an API key"));
    }
    if provider == crate::provider::ProviderId::Loadtest && !caller.administrator() {
        return Err(denied());
    }
    let document = replaced(app, &caller.user_id, connection, &api_key, custom).await?;
    let reference = format!("provider_credential:{}", uuid::Uuid::new_v4());
    app.store
        .user_models(&caller.user_id)
        .await?
        .put(&reference, &document)
        .await?;
    Ok(reference)
}
/// Delete a staged key's credential document (a pending key replaced, removed or discarded).
pub async fn forget_staged_key<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    owner: &str,
    reference: &str,
) -> Result<(), ApiError> {
    app.store
        .user_models(owner)
        .await?
        .delete(reference)
        .await?;
    Ok(())
}
/// Make a staged key live: point `owner`'s connection `id` at `reference` and delete the
/// replaced credential document. A connection that is gone, or no longer the owner's, drops
/// the staged key instead.
pub async fn swap_connection_key<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    owner: &str,
    id: &str,
    reference: &str,
) -> Result<(), ApiError> {
    let _guard = app.gate.lock().await;
    let mut catalog = app.store.model_catalog_of(owner).await?;
    let Some(connection) = catalog
        .connections
        .get_mut(id)
        .filter(|c| c.owner_id == owner && !c.revoked)
    else {
        return forget_staged_key(app, owner, reference).await;
    };
    let old_reference = std::mem::replace(&mut connection.credential_ref, reference.to_owned());
    app.store
        .save_model_catalog(&catalog, catalog.revision)
        .await?;
    forget_replaced(app, owner, &catalog, &old_reference).await
}
/// The caller's one bridge link secret, created on first use: every bridge model of every
/// bridge provider the caller saves shares it, so one paired client (with its routes) serves
/// all of them. Only the host's bridge queue uses it; clients pair with one-time codes and hold
/// their own secrets. `_provider` is kept for callers that still name one. The caller holds
/// `app.gate`.
async fn bridge_provider_secret<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    owner: &str,
    _provider: crate::provider::ProviderId,
) -> Result<String, ApiError> {
    // One link per owner since routes (2026-12-04); the older per-provider secrets
    // (`harness_bridge_provider:<owner>:<provider>`) are no longer read.
    let key = format!("harness_bridge_provider:{owner}");
    // The owner's own model database holds their link secret.
    let db = app.store.user_models(owner).await?;
    if let Some(secret) = db
        .get(&key)
        .await?
        .and_then(|v| v["secret"].as_str().map(str::to_owned))
    {
        return Ok(secret);
    }
    let secret = format!(
        "hbl_{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    );
    db.put(&key, &json!({"secret":secret})).await?;
    Ok(secret)
}
/// The catalog's own link secret, for an administrator pairing or managing the clients that
/// answer the catalog's bridge models. `provider`, when given, must name a bridge provider
/// (older endpoints); the link is the same for all of them.
pub async fn catalog_bridge_link_secret<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: &Value,
    provider: Option<&str>,
) -> Result<String, ApiError> {
    if !principal(app, identity).await?.administrator() {
        return Err(denied());
    }
    if let Some(provider) = provider {
        bridge_provider_named(provider)?;
    }
    let _guard = app.gate.lock().await;
    Ok(app
        .store
        .platform_bridge_secret(true)
        .await?
        .unwrap_or_default())
}
fn bridge_provider_named(provider: &str) -> Result<crate::provider::ProviderId, ApiError> {
    serde_json::from_value::<crate::provider::ProviderId>(json!(provider))
        .ok()
        .filter(|p| p.is_bridge())
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "Not a bridge provider".into()))
}
/// The caller's own link secret (`provider`, when given, must name a bridge provider). Bridge
/// models saved before the secret existed, or on an older per-provider secret, are moved onto
/// it, so pairing covers all of them.
pub async fn bridge_link_secret<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: &Value,
    provider: Option<&str>,
) -> Result<String, ApiError> {
    let caller = principal(app, identity).await?;
    let named = match provider {
        Some(provider) => bridge_provider_named(provider)?,
        None => crate::provider::ProviderId::ClaudeBridge,
    };
    let _guard = app.gate.lock().await;
    let secret = bridge_provider_secret(app, &caller.user_id, named).await?;
    let catalog = app.store.model_catalog_of(&caller.user_id).await?;
    let db = app.store.user_models(&caller.user_id).await?;
    for connection in catalog.connections.values().filter(|c| {
        c.owner_id == caller.user_id && !c.revoked && c.transport.provider_id().is_bridge()
    }) {
        let saved = db.get(&connection.credential_ref).await?;
        if saved.as_ref().and_then(|v| v["api_key"].as_str()) != Some(secret.as_str()) {
            db.put(&connection.credential_ref, &json!({"api_key":secret}))
                .await?;
        }
    }
    Ok(secret)
}
pub async fn discover<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    input: Discovery,
    discovery: &impl crate::discovery::ModelDiscovery,
) -> Api {
    let caller = principal(&app, &identity).await?;
    if !caller.administrator() {
        byo_credential_permission(&app, &caller).await?;
    }
    let (provider, tokens) = if let Some(id) = input.connection_id {
        if input.provider.is_some() || input.api_key.is_some() || input.custom.is_some() {
            return Err(super::bad("Use one discovery credential source"));
        }
        let catalog = app.store.model_catalog_of(&caller.user_id).await?;
        let connection = catalog
            .connections
            .get(&id)
            .filter(|c| c.owner_id == caller.user_id && !c.revoked && c.transport.uses_api_key())
            .ok_or_else(denied)?;
        (
            connection.transport.provider_id(),
            app.store
                .user_models(&caller.user_id)
                .await?
                .get(&connection.credential_ref)
                .await?
                .ok_or_else(denied)?,
        )
    } else {
        let provider = input
            .provider
            .ok_or_else(|| super::bad("Provider required"))?;
        let key = input
            .api_key
            .ok_or_else(|| super::bad("API key required"))?;
        if !key.bytes().all(|b| b.is_ascii_graphic())
            || !(8..=512).contains(&key.len())
            || !provider.uses_api_key()
        {
            return Err(super::bad("Invalid discovery credential or provider"));
        }
        let tokens = keyed(provider, &key, input.custom)?;
        (provider, tokens)
    };
    Ok(Json(
        app.provider
            .discover_models(
                provider,
                &tokens,
                tokio_util::sync::CancellationToken::new(),
                discovery,
            )
            .await
            .map_err(|error| {
                match error.downcast_ref::<crate::provider::ProviderFailure>() {
                    // Not sent: the saved key belongs to an earlier address.
                    Some(failure)
                        if failure.kind
                            == crate::model_selection::FailureKind::InvalidCredentials
                            && failure.http_status.is_none() =>
                    {
                        super::conflict(&failure.to_string())
                    }
                    // The person's own address does not lead to a public server.
                    Some(failure)
                        if provider == ProviderId::CUSTOM
                            && failure.kind
                                == crate::model_selection::FailureKind::ModelUnavailable
                            && failure.http_status.is_none() =>
                    {
                        super::bad(&failure.to_string())
                    }
                    _ => ApiError(
                        StatusCode::BAD_GATEWAY,
                        "Provider discovery unavailable; check provider and credential".into(),
                    ),
                }
            })?,
    ))
}

pub fn denied() -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        "Agent or model administration unavailable".into(),
    )
}
