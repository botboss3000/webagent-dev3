//! The random data key of one group of accounts' own database file. The installation key wraps
//! it; the group's ID is bound to every record as associated data, so a record copied into
//! another group's file does not open there. The envelope is an on-disk contract.
use crate::codec::{key_from, Codec};
use aes_gcm::{
    aead::{Aead, KeyInit, Payload},
    Aes256Gcm, Nonce,
};
use anyhow::{anyhow, ensure, Result};
use rand::RngCore;
use serde_json::{json, Value};
use std::sync::Arc;
use webagent_platform::secret::SecretBytes;

const ENVELOPE: &[u8; 8] = b"ACCOUNT1";
const NONCE_END: usize = ENVELOPE.len() + 12;
/// Envelope, nonce and the authentication tag of an empty record.
const SHORTEST: usize = NONCE_END + 16;

/// Seals and opens the records of one group of accounts. Clones share the expanded key.
#[derive(Clone)]
pub struct AccountsCipher {
    key: Arc<Aes256Gcm>,
    accounts_id: Arc<str>,
}

impl AccountsCipher {
    /// A new key for the group `accounts_id`, and the same key wrapped for its file.
    pub fn create(codec: &Codec, accounts_id: &str) -> Result<(Self, Vec<u8>)> {
        let mut key = SecretBytes::zeroed(32);
        rand::rngs::OsRng.fill_bytes(key.expose_mut());
        let wrapped =
            codec.seal(&json!({"version":1,"accounts_id":accounts_id,"key":key.expose()}))?;
        Ok((Self::from_key(&key, accounts_id)?, wrapped))
    }

    /// The key that [`Self::create`] wrapped for the group `accounts_id`.
    pub fn open(codec: &Codec, accounts_id: &str, wrapped: &[u8]) -> Result<Self> {
        let value = codec.unseal(wrapped)?;
        ensure!(
            value["version"] == 1 && value["accounts_id"] == accounts_id,
            "Accounts key identity mismatch"
        );
        Self::from_key(&key_from(&value["key"])?, accounts_id)
    }

    fn from_key(key: &SecretBytes, accounts_id: &str) -> Result<Self> {
        Ok(Self {
            key: Arc::new(
                Aes256Gcm::new_from_slice(key.expose())
                    .map_err(|_| anyhow!("Invalid accounts key"))?,
            ),
            accounts_id: Arc::from(accounts_id),
        })
    }

    pub fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        let mut nonce = [0; 12];
        rand::thread_rng().fill_bytes(&mut nonce);
        let mut sealed = ENVELOPE.to_vec();
        sealed.extend(nonce);
        sealed.extend(
            self.key
                .encrypt(
                    Nonce::from_slice(&nonce),
                    Payload {
                        msg: &serde_json::to_vec(value)?,
                        aad: self.accounts_id.as_bytes(),
                    },
                )
                .map_err(|_| anyhow!("Account record encryption failed"))?,
        );
        Ok(sealed)
    }

    /// Only this group's own records: one under the installation key is refused too.
    pub fn unseal(&self, data: &[u8]) -> Result<Value> {
        ensure!(
            data.len() >= SHORTEST && data.starts_with(ENVELOPE),
            "Invalid account record envelope"
        );
        let plain = self
            .key
            .decrypt(
                Nonce::from_slice(&data[ENVELOPE.len()..NONCE_END]),
                Payload {
                    msg: &data[NONCE_END..],
                    aad: self.accounts_id.as_bytes(),
                },
            )
            .map_err(|_| anyhow!("Account record authentication failed"))?;
        Ok(serde_json::from_slice(&plain)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_opens_only_with_its_own_groups_key() {
        let codec = Codec::new(&[7; 32]).unwrap();
        let (one, wrapped) = AccountsCipher::create(&codec, "group_one").unwrap();
        let (two, _) = AccountsCipher::create(&codec, "group_two").unwrap();
        let record = json!({"user_id":"someone"});
        let sealed = one.seal(&record).unwrap();
        let again = AccountsCipher::open(&codec, "group_one", &wrapped).unwrap();
        assert_eq!(again.unseal(&sealed).unwrap(), record);
        assert!(two.unseal(&sealed).is_err());
        assert!(codec.unseal(&sealed).is_err());
        assert!(one.unseal(&codec.seal(&record).unwrap()).is_err());
        assert!(one.unseal(&sealed[..SHORTEST - 1]).is_err());

        assert!(AccountsCipher::open(&codec, "group_two", &wrapped).is_err());
        let other = Codec::new(&[8; 32]).unwrap();
        assert!(AccountsCipher::open(&other, "group_one", &wrapped).is_err());
    }

    #[test]
    fn the_same_key_does_not_open_a_record_of_another_group() {
        let key = SecretBytes::new(vec![9; 32]);
        let one = AccountsCipher::from_key(&key, "group_one").unwrap();
        let two = AccountsCipher::from_key(&key, "group_two").unwrap();
        assert!(two.unseal(&one.seal(&json!({})).unwrap()).is_err());
    }
}
