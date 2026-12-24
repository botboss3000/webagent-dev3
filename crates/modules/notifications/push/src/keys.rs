//! The server's signing key and the signed tokens push services ask for (VAPID, RFC 8292).
//!
//! One P-256 key per installation, made on first use like the address lookup key
//! (`crates/modules/accounts/src/address_lookup.rs`) and kept sealed in `docs` under
//! [`KEY_DOC`]. Its id is stored with each device. An administrator can replace it after a
//! theft ([`replace`]); a device that subscribed with the old key is not sent to until the app
//! is opened there and subscribes again.
use anyhow::{anyhow, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::sync::Mutex;
use webagent_platform::secret::SecretBytes;

/// The `docs` key of the sealed server key.
pub const KEY_DOC: &str = "push_server_key";
/// How long a token stays valid at the push service.
const TOKEN_LIFE_SECONDS: u64 = 12 * 60 * 60;
/// How long one token is reused before a new one is made.
const TOKEN_REUSE_SECONDS: u64 = 6 * 60 * 60;
/// Most tokens kept at once: one per push-service origin and key.
const MAX_TOKENS: usize = 64;

/// Seals and opens the key document: the store's codec in the app.
pub trait Sealer {
    fn seal(&self, value: &Value) -> Result<Vec<u8>>;
    fn unseal(&self, data: &[u8]) -> Result<Value>;
}

impl Sealer for webagent_host_core::StoreCore {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        webagent_host_core::StoreCore::seal(self, value)
    }
    fn unseal(&self, data: &[u8]) -> Result<Value> {
        webagent_host_core::StoreCore::unseal(self, data)
    }
}

/// The server key, opened.
pub struct ServerKey {
    pair: EcdsaKeyPair,
    /// The uncompressed public key (65 bytes), as browsers subscribe with it.
    public: Vec<u8>,
    /// Which key this is: the first 16 characters of the base64url SHA-256 of the public key.
    id: String,
}

impl ServerKey {
    fn from_pkcs8(pkcs8: &[u8]) -> Result<Self> {
        let pair = EcdsaKeyPair::from_pkcs8(
            &ECDSA_P256_SHA256_FIXED_SIGNING,
            pkcs8,
            &SystemRandom::new(),
        )
        .map_err(|_| anyhow!("Notification key unreadable"))?;
        let public = pair.public_key().as_ref().to_vec();
        let digest = ring::digest::digest(&ring::digest::SHA256, &public);
        let id = URL_SAFE_NO_PAD.encode(digest.as_ref())[..16].to_owned();
        Ok(Self { pair, public, id })
    }

    /// The public key in base64url, as `applicationServerKey` and the `k=` header part.
    #[must_use]
    pub fn public(&self) -> String {
        URL_SAFE_NO_PAD.encode(&self.public)
    }

    /// The key's id.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    /// A token for the push service at `audience` (its origin, `https://host`), naming
    /// `subject` (this installation's public address), valid for 12 hours from `now`.
    fn token(&self, audience: &str, subject: &str, now: u64) -> Result<String> {
        let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&json!({
            "aud": audience,
            "exp": now + TOKEN_LIFE_SECONDS,
            "sub": subject,
        }))?);
        let signed = format!("{header}.{claims}");
        let signature = self
            .pair
            .sign(&SystemRandom::new(), signed.as_bytes())
            .map_err(|_| anyhow!("Notification token could not be signed"))?;
        Ok(format!(
            "{signed}.{}",
            URL_SAFE_NO_PAD.encode(signature.as_ref())
        ))
    }
}

/// A new key as a PKCS#8 document. This copy of its bytes is wiped when dropped; the signing
/// library's key object ([`ServerKey`]) and the JSON text made to seal it are not.
fn generate() -> Result<SecretBytes> {
    let document =
        EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &SystemRandom::new())
            .map_err(|_| anyhow!("Notification key could not be made"))?;
    Ok(SecretBytes::new(document.as_ref().to_vec()))
}

fn seal(sealer: &impl Sealer, pkcs8: &SecretBytes) -> Result<Vec<u8>> {
    sealer.seal(&json!({"pkcs8": URL_SAFE_NO_PAD.encode(pkcs8.expose())}))
}

fn open(sealer: &impl Sealer, sealed: &[u8]) -> Result<ServerKey> {
    let pkcs8 = sealer.unseal(sealed)?["pkcs8"]
        .as_str()
        .and_then(|text| URL_SAFE_NO_PAD.decode(text).ok())
        .map(SecretBytes::new)
        .ok_or_else(|| anyhow!("Notification key unreadable"))?;
    ServerKey::from_pkcs8(pkcs8.expose())
}

async fn read(pool: &SqlitePool) -> Result<Option<Vec<u8>>> {
    Ok(
        sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
            .bind(KEY_DOC)
            .fetch_optional(pool)
            .await?,
    )
}

/// Store `sealed` as the key unless one is stored already, so concurrent first uses agree on
/// the first.
async fn insert_first(pool: &SqlitePool, sealed: &[u8]) -> Result<()> {
    sqlx::query("INSERT OR IGNORE INTO docs(key,value) VALUES(?,?)")
        .bind(KEY_DOC)
        .bind(sealed)
        .execute(pool)
        .await?;
    Ok(())
}

/// The installation's key, made on first use. Concurrent first uses agree: only the first
/// insert is kept and every caller reads the stored key back.
pub async fn current(pool: &SqlitePool, sealer: &impl Sealer) -> Result<ServerKey> {
    let sealed = match read(pool).await? {
        Some(sealed) => sealed,
        None => {
            insert_first(pool, &seal(sealer, &generate()?)?).await?;
            read(pool)
                .await?
                .ok_or_else(|| anyhow!("Notification key unavailable"))?
        }
    };
    open(sealer, &sealed)
}

/// Replace the key with a new one (after a theft) and return it.
pub async fn replace(pool: &SqlitePool, sealer: &impl Sealer) -> Result<ServerKey> {
    let pkcs8 = generate()?;
    let key = ServerKey::from_pkcs8(pkcs8.expose())?;
    sqlx::query("INSERT OR REPLACE INTO docs(key,value) VALUES(?,?)")
        .bind(KEY_DOC)
        .bind(seal(sealer, &pkcs8)?)
        .execute(pool)
        .await?;
    Ok(key)
}

/// Tokens made, by push-service origin and key id: the token and when it was made.
static TOKENS: Mutex<Option<HashMap<(String, String), (String, u64)>>> = Mutex::new(None);

/// The `Authorization` header value for a push to the service at `audience`: a token kept per
/// origin and key (Microsoft uses many hosts, and Apple refuses a token made for another),
/// reused for 6 hours. A token made at a later time than `now` (the clock was fast and has
/// been corrected) counts as old.
pub fn authorization(key: &ServerKey, audience: &str, subject: &str, now: u64) -> Result<String> {
    let slot = (audience.to_owned(), key.id.clone());
    let mut tokens = TOKENS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let tokens = tokens.get_or_insert_with(HashMap::new);
    let token = match tokens.get(&slot) {
        Some((token, made))
            if now
                .checked_sub(*made)
                .is_some_and(|age| age < TOKEN_REUSE_SECONDS) =>
        {
            token.clone()
        }
        _ => {
            let token = key.token(audience, subject, now)?;
            if tokens.len() >= MAX_TOKENS {
                tokens.clear();
            }
            tokens.insert(slot, (token.clone(), now));
            token
        }
    };
    Ok(format!("vapid t={token}, k={}", key.public()))
}

/// Forget the token kept for `audience` and `key`, so the next push makes a fresh one.
pub fn forget(key: &ServerKey, audience: &str) {
    if let Some(tokens) = TOKENS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_mut()
    {
        tokens.remove(&(audience.to_owned(), key.id.clone()));
    }
}

/// A fresh key that is stored nowhere, for other modules' tests.
#[cfg(test)]
pub(crate) fn unstored() -> ServerKey {
    ServerKey::from_pkcs8(generate().expect("key").expose()).expect("key")
}

#[cfg(test)]
#[path = "keys_tests.rs"]
mod tests;
