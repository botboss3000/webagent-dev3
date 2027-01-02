//! Keyed lookup values of email addresses: HMAC-SHA-256 of the lower-cased address under a
//! random installation key. Plain columns (the mail caps, and later the unique verified
//! address) hold this value instead of the address, so a lookup decrypts nothing and the
//! value alone reveals nothing without the key.
//!
//! The key is made once, sealed with the installation key in the
//! application database's `docs` and never leaves the app.
use anyhow::{anyhow, Result};
use rand::RngCore;
use ring::hmac;
use serde_json::json;
use webagent_platform::secret::SecretBytes;

use crate::{RecordCodec, Repository};

const KEY_DOC: &str = "address_lookup_key";

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    text.len()
        .is_multiple_of(2)
        .then(|| {
            (0..text.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
                .collect::<Option<Vec<u8>>>()
        })
        .flatten()
}

/// The lookup value of `address` under `key` (case-insensitive). Callers inside a write
/// transaction read the key first, so making it never waits on their own lock.
pub(crate) fn lookup_with(key: &hmac::Key, address: &str) -> Vec<u8> {
    hmac::sign(key, address.to_ascii_lowercase().as_bytes())
        .as_ref()
        .to_vec()
}

impl<C: RecordCodec> Repository<'_, C> {
    /// The installation's lookup key, made on first use. Concurrent first uses agree: only the
    /// first insert is kept and every caller reads the stored key back.
    pub(crate) async fn address_lookup_key(&self) -> Result<hmac::Key> {
        let read = || async move {
            sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                .bind(KEY_DOC)
                .fetch_optional(self.app_pool)
                .await
        };
        let sealed = match read().await? {
            Some(sealed) => sealed,
            None => {
                let mut key = SecretBytes::zeroed(32);
                rand::rngs::OsRng.fill_bytes(key.expose_mut());
                sqlx::query("INSERT OR IGNORE INTO docs(key,value) VALUES(?,?)")
                    .bind(KEY_DOC)
                    .bind(self.seal_app(&json!({"key": hex(key.expose())}))?)
                    .execute(self.app_pool)
                    .await?;
                read()
                    .await?
                    .ok_or_else(|| anyhow!("Address lookup key unavailable"))?
            }
        };
        // The decoded key is wiped when dropped; ring's `hmac::Key` keeps its own derived pads.
        let key = self.unseal_app(&sealed)?["key"]
            .as_str()
            .and_then(unhex)
            .map(SecretBytes::new)
            .filter(|key| key.len() == 32)
            .ok_or_else(|| anyhow!("Address lookup key unreadable"))?;
        Ok(hmac::Key::new(hmac::HMAC_SHA256, key.expose()))
    }

    /// A name for the guests of the website `origin` in `group`, for a browser to keep them under.
    /// It differs between groups and says nothing about them. No address holds a zero byte, so it
    /// is never the lookup of one.
    pub async fn website_guests(
        &self,
        group: &crate::groups::AccountsId,
        origin: &str,
    ) -> Result<String> {
        let key = self.address_lookup_key().await?;
        let name = format!("website guests\0{}\0{origin}", group.as_str());
        Ok(hex(&hmac::sign(&key, name.as_bytes()).as_ref()[..16]))
    }
    /// The keyed lookup value of `address` (case-insensitive).
    pub async fn address_lookup(&self, address: &str) -> Result<Vec<u8>> {
        Ok(lookup_with(&self.address_lookup_key().await?, address))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn hex_round_trips_and_refuses_odd_or_bad_text() {
        let bytes = [0u8, 1, 171, 255];
        assert_eq!(super::hex(&bytes), "0001abff");
        assert_eq!(super::unhex("0001abff").as_deref(), Some(&bytes[..]));
        assert_eq!(super::unhex("abc"), None);
        assert_eq!(super::unhex("zz"), None);
    }
}
