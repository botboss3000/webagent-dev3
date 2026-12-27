//! Reading and changing the stored connection. The connection lives in the agent's database
//! (sealed with the agent's key); its secret is a separate application record, so a visitor's
//! run can use it while nobody can read it back.
use crate::connection::{audit_doc, credential_key, doc, Catalog, Connection, Secret};
use crate::{Kind, Shop};
use anyhow::Result;
use serde_json::{json, Value};
use webagent_host_core::StoreCore;

/// The agent's stored connection; empty when none was ever saved.
pub async fn catalog(agent_store: &StoreCore, agent: &str) -> Result<Catalog> {
    Ok(agent_store
        .get(&doc(agent))
        .await?
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default())
}

/// The shop a tool may call now: the connection is on (or `even_off`, for the page's test)
/// and its secret (when Shopify needs one) belongs to this agent, this software and this exact
/// host. `None` when it is not usable.
pub async fn usable(
    agent_store: &StoreCore,
    app_store: &StoreCore,
    agent: &str,
    even_off: bool,
) -> Result<Option<(Connection, Shop)>> {
    let Some(connection) = catalog(agent_store, agent).await?.connection else {
        return Ok(None);
    };
    if !connection.enabled && !even_off {
        return Ok(None);
    }
    let secret = if connection.credential_ref.is_empty() {
        None
    } else {
        let stored = app_store.get(&connection.credential_ref).await?;
        let secret: Option<Secret> = stored.map(serde_json::from_value).transpose()?;
        match secret {
            Some(secret) if secret.fits(agent, &connection) => Some(secret),
            _ => return Ok(None),
        }
    };
    if connection.kind == Kind::Shopify && secret.is_none() {
        return Ok(None);
    }
    let shop = Shop {
        kind: connection.kind,
        host: connection.host.clone(),
        client_id: secret
            .as_ref()
            .map(|s| s.client_id.clone())
            .unwrap_or_default(),
        client_secret: secret.map(|s| s.client_secret).unwrap_or_default(),
        token_key: connection.credential_ref.clone(),
    };
    Ok(Some((connection, shop)))
}

/// A change an owner or operator asked for on the page.
pub struct Change {
    pub actor: String,
    pub expected_revision: u64,
    /// `None` removes the connection.
    pub connection: Option<Connection>,
    /// A new secret's id and value, stored before the connection names it.
    pub new_secret: Option<(String, Secret)>,
    pub now: u64,
}

/// Apply `change` as one step: the revision must still be `expected_revision`. The old secret
/// belongs to the old address and software: a new Shopify address without a new secret is
/// refused, and a change to WooCommerce without a key drops the old one. Returns the new catalog
/// and the secret reference that is no longer used.
pub async fn change(
    agent_store: &StoreCore,
    app_store: &StoreCore,
    agent: &str,
    change: Change,
) -> Result<std::result::Result<(Catalog, Option<String>), &'static str>> {
    let new_reference = change.new_secret.as_ref().map(|(id, _)| credential_key(id));
    if let (Some(reference), Some((_, secret))) = (&new_reference, &change.new_secret) {
        app_store
            .put(reference, &serde_json::to_value(secret)?)
            .await?;
    }
    let outcome = agent_store
        .update(&doc(agent), |stored: Option<Value>| {
            let before: Catalog = match stored.clone().map(serde_json::from_value).transpose() {
                Ok(before) => before.unwrap_or_default(),
                Err(_) => return (stored, Err("The stored connection could not be read.")),
            };
            if before.revision != change.expected_revision {
                return (stored, Err("The connection changed; reload before saving."));
            }
            let previous = before.connection.as_ref();
            let mut next = change.connection.clone();
            if let Some(next) = next.as_mut() {
                next.updated_by.clone_from(&change.actor);
                next.updated_at = change.now;
                next.credential_ref = match (&new_reference, previous) {
                    (Some(reference), _) => reference.clone(),
                    (None, Some(old)) if old.host == next.host && old.kind == next.kind => {
                        old.credential_ref.clone()
                    }
                    // Shopify cannot work without its app's secret; WooCommerce's read key is
                    // optional, so there the old one is dropped (it belongs to the old address).
                    (None, Some(old))
                        if !old.credential_ref.is_empty() && next.kind == Kind::Shopify =>
                    {
                        return (stored, Err("A new shop address needs the secret again."))
                    }
                    _ => String::new(),
                };
            }
            let Some(revision) = before.revision.checked_add(1) else {
                return (stored, Err("The connection cannot be changed any more."));
            };
            let unused = previous
                .map(|old| old.credential_ref.clone())
                .filter(|old| {
                    !old.is_empty() && next.as_ref().is_none_or(|n| &n.credential_ref != old)
                });
            let catalog = Catalog {
                revision,
                connection: next,
            };
            match serde_json::to_value(&catalog) {
                Ok(value) => (Some(value), Ok((catalog, unused))),
                Err(_) => (stored, Err("The connection could not be stored.")),
            }
        })
        .await;
    let outcome = match outcome {
        Ok(outcome) => outcome,
        Err(error) => {
            if let Some(reference) = &new_reference {
                let _ = app_store.delete(reference).await;
            }
            return Err(error);
        }
    };
    match &outcome {
        Ok((catalog, unused)) => {
            let what = if catalog.connection.is_some() {
                "saved"
            } else {
                "removed"
            };
            agent_store
                .put(
                    &audit_doc(agent, catalog.revision),
                    &json!({"actor_id": change.actor, "action": what, "revision": catalog.revision,
                            "secret_replaced": new_reference.is_some(), "at": change.now}),
                )
                .await?;
            if let Some(unused) = unused {
                crate::shopify::forget(unused);
                app_store.delete(unused).await?;
            }
        }
        Err(_) => {
            if let Some(reference) = &new_reference {
                app_store.delete(reference).await?;
            }
        }
    }
    Ok(outcome)
}
