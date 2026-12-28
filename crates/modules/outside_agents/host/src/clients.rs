//! Which app an outside agent is. An app with a published document is that document's address;
//! any other registers itself, and its client id is its own sealed registration, so nothing is
//! stored for it and there is nothing to fill up.
use crate::https;
use anyhow::Result;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use webagent_accounts::LoginAttempts;
use webagent_outside_agents::{client_of_document, document_address, Client, Registration};
use webagent_storage_host::StorageStore;

/// Marks the client id of an app that registered itself.
const REGISTERED: &str = "dcr.";
const SEAL: &[u8] = b"outside-client:v1";
/// Longest published document read, in bytes.
pub(crate) const MAX_DOCUMENT: usize = 8 * 1024;

/// Why an app is not known.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unknown {
    /// The client id is neither a published document's address nor one given out here.
    Id,
    /// Its document cannot be read, or does not describe an app that can sign in here.
    Document,
    /// Too many apps introduce themselves at the moment; wait this many seconds.
    Busy(u64),
}

/// Count one registration or document read, all callers together: neither needs a sign-in, and
/// hosted assistants share their addresses. Gives the seconds to wait when it is one too many.
pub(crate) async fn admit_setup(
    attempts: &LoginAttempts,
    most: u32,
    now: u64,
) -> std::result::Result<(), u64> {
    const KEY: &str = "outside:setups";
    if attempts.hit_shared(KEY.into(), most, 60, now).await {
        Ok(())
    } else {
        Err(attempts.retry_after(KEY, most, now).await.max(1))
    }
}

pub(crate) fn register(store: &StorageStore, registration: &Registration) -> Result<String> {
    let sealed = store
        .codec
        .seal_bytes(SEAL, &serde_json::to_vec(registration)?)?;
    Ok(format!("{REGISTERED}{}", URL_SAFE_NO_PAD.encode(sealed)))
}

fn registered(store: &StorageStore, client_id: &str) -> Option<Client> {
    let sealed = URL_SAFE_NO_PAD
        .decode(client_id.strip_prefix(REGISTERED)?)
        .ok()?;
    let plain = store.codec.unseal_bytes(SEAL, &sealed).ok()?;
    let registration: Registration = serde_json::from_slice(&plain).ok()?;
    Some(registration.client(client_id))
}

/// The app behind `client_id`. Reads a published document anew each time: it is needed once per
/// sign-in, and a document its owner corrected must count at once. `origin` is this app's own
/// address, whose files prove nothing about who an outside app is.
pub async fn client(
    store: &StorageStore,
    attempts: &LoginAttempts,
    setups_per_minute: u32,
    origin: &str,
    client_id: &str,
    now: u64,
) -> std::result::Result<Client, Unknown> {
    if client_id.starts_with(REGISTERED) {
        return registered(store, client_id).ok_or(Unknown::Id);
    }
    let address = document_address(client_id).ok_or(Unknown::Id)?;
    if address.origin().ascii_serialization() == origin {
        return Err(Unknown::Id);
    }
    admit_setup(attempts, setups_per_minute, now)
        .await
        .map_err(Unknown::Busy)?;
    let document = https::read(&address, MAX_DOCUMENT).await.map_err(|error| {
        tracing::info!(%error, "The document of an outside agent's app could not be read");
        Unknown::Document
    })?;
    let document = serde_json::from_slice(&document).map_err(|_| Unknown::Document)?;
    client_of_document(&address, &document).ok_or(Unknown::Document)
}
