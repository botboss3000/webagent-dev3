//! A connection's signing keys.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ring::rand::{SecureRandom, SystemRandom};
use std::fmt;
use webagent_platform::secret::SecretBytes;

/// Random bytes behind a secret and behind a key ID.
const SECRET_BYTES: usize = 32;
const ID_BYTES: usize = 12;

/// Why a key could not be made or read back.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyError {
    /// The system gave no random bytes.
    Random,
    /// Not a key this crate made.
    Invalid,
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Random => "No random bytes available",
            Self::Invalid => "Invalid website pass key",
        })
    }
}

impl std::error::Error for KeyError {}

/// One signing key, bound to its connection. The secret is the text the owner copies to the
/// client's server, and that text's own bytes are the HMAC key: the usual libraries sign with a
/// string as it is, so nobody has to decode anything.
pub struct Key {
    id: String,
    connection_id: String,
    secret: SecretBytes,
}

/// Whether `text` is exactly what encoding `len` bytes gives.
fn encodes(text: &[u8], len: usize) -> bool {
    URL_SAFE_NO_PAD
        .decode(text)
        .is_ok_and(|bytes| SecretBytes::new(bytes).len() == len)
}

/// Whether `id` has the form of a key ID, so that it can be looked up.
pub(crate) fn valid_id(id: &str) -> bool {
    encodes(id.as_bytes(), ID_BYTES)
}

impl Key {
    /// A new random key for the connection `connection_id`.
    pub fn generate(connection_id: &str) -> Result<Self, KeyError> {
        if connection_id.is_empty() {
            return Err(KeyError::Invalid);
        }
        let random = SystemRandom::new();
        let mut id = [0u8; ID_BYTES];
        let mut secret = SecretBytes::zeroed(SECRET_BYTES);
        random.fill(&mut id).map_err(|_| KeyError::Random)?;
        random
            .fill(secret.expose_mut())
            .map_err(|_| KeyError::Random)?;
        Ok(Self {
            id: URL_SAFE_NO_PAD.encode(id),
            connection_id: connection_id.to_owned(),
            secret: URL_SAFE_NO_PAD.encode(secret.expose()).into(),
        })
    }

    /// A key read back from storage; anything [`Key::generate`] could not have made is refused.
    pub fn from_stored(
        id: String,
        connection_id: String,
        secret: SecretBytes,
    ) -> Result<Self, KeyError> {
        if connection_id.is_empty() || !valid_id(&id) || !encodes(secret.expose(), SECRET_BYTES) {
            return Err(KeyError::Invalid);
        }
        Ok(Self {
            id,
            connection_id,
            secret,
        })
    }

    /// The key ID (`kid`), which is not secret.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The connection the key belongs to, which a pass names as its `aud`.
    pub fn connection_id(&self) -> &str {
        &self.connection_id
    }

    /// The secret text: to show once and to store sealed, never to log.
    pub fn secret(&self) -> &SecretBytes {
        &self.secret
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Key")
            .field("id", &self.id)
            .field("connection_id", &self.connection_id)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[test]
    fn a_new_key_is_random_and_reads_back() {
        let key = Key::generate("site").unwrap();
        let other = Key::generate("site").unwrap();
        assert_eq!((key.id().len(), key.secret().len()), (16, 43));
        assert_ne!(key.id(), other.id());
        assert_ne!(key.secret().expose(), other.secret().expose());
        let stored = Key::from_stored(
            key.id().to_owned(),
            key.connection_id().to_owned(),
            SecretBytes::new(key.secret().expose().to_vec()),
        )
        .unwrap();
        assert_eq!(stored.id(), key.id());
        assert_eq!(stored.connection_id(), "site");
        assert_eq!(stored.secret().expose(), key.secret().expose());
    }

    #[test]
    fn a_damaged_or_weak_stored_key_is_refused() {
        let key = Key::generate("site").unwrap();
        let good = key.secret().expose().to_vec();
        let read = |id: &str, connection: &str, secret: Vec<u8>| {
            Key::from_stored(id.into(), connection.into(), SecretBytes::new(secret)).err()
        };
        assert_eq!(read(key.id(), "site", good.clone()), None);
        assert_eq!(read(key.id(), "", good.clone()), Some(KeyError::Invalid));
        assert_eq!(read("", "site", good.clone()), Some(KeyError::Invalid));
        assert_eq!(read("short", "site", good.clone()), Some(KeyError::Invalid));
        for secret in [Vec::new(), good[..42].to_vec(), b"!".repeat(43)] {
            assert_eq!(read(key.id(), "site", secret), Some(KeyError::Invalid));
        }
        assert_eq!(Key::generate("").err(), Some(KeyError::Invalid));
    }

    #[test]
    fn debug_never_shows_the_secret() {
        let key = Key::generate("site").unwrap();
        let secret = String::from_utf8(key.secret().expose().to_vec()).unwrap();
        let shown = format!("{key:?}");
        assert!(shown.contains(key.id()));
        assert!(!shown.contains(&secret));
    }
}
