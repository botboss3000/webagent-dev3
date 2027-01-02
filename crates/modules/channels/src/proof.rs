//! The webhook's proof. Telegram sends back, in `X-Telegram-Bot-Api-Secret-Token`, the secret
//! this app gave it when setting the webhook. Only its SHA-256 is kept in a plain column; the
//! secret itself stays in the sealed credential.
use sha2::{Digest, Sha256};

/// The header Telegram puts the secret in.
pub const TELEGRAM_HEADER: &str = "x-telegram-bot-api-secret-token";
/// Characters of a secret this app makes: Telegram allows 1 to 256 of `A-Z a-z 0-9 _ -`.
pub const SECRET_LENGTH: usize = 64;

/// The stored digest of `secret`.
#[must_use]
pub fn digest(secret: &str) -> [u8; 32] {
    Sha256::digest(secret.as_bytes()).into()
}

/// A secret from 32 random bytes, as 64 hex characters (all allowed by Telegram).
#[must_use]
pub fn secret_from(random: &[u8; 32]) -> String {
    hex::encode(random)
}

/// Whether `sent` (the header as received, if any) proves the stored digest `stored`. The two
/// digests are compared without stopping at the first difference, so the time says nothing.
#[must_use]
pub fn proves(sent: Option<&[u8]>, stored: &[u8]) -> bool {
    let Some(sent) = sent else {
        return false;
    };
    if sent.is_empty() || sent.len() > 256 || stored.len() != 32 {
        return false;
    }
    let made: [u8; 32] = Sha256::digest(sent).into();
    made.iter()
        .zip(stored)
        .fold(0_u8, |seen, (a, b)| seen | (a ^ b))
        == 0
}

/// The keyed digest of a sender id or a bot account, so plain columns never hold the id. The
/// ids are short numbers, so a plain hash could be reversed by trying them all; with `key`, a
/// secret the app keeps sealed, a copy of the database alone tells nothing. `app` and `space`
/// keep the digests of different apps and uses apart. HMAC-SHA-256 (RFC 2104).
#[must_use]
pub fn id_digest(key: &[u8; 32], app: &str, space: &str, id: &str) -> [u8; 32] {
    let mut message = Vec::new();
    for part in [app, space, id] {
        message.extend_from_slice(&u64::try_from(part.len()).unwrap_or(u64::MAX).to_be_bytes());
        message.extend_from_slice(part.as_bytes());
    }
    hmac(key, &message)
}

/// HMAC-SHA-256 with a 32-byte key.
fn hmac(key: &[u8; 32], message: &[u8]) -> [u8; 32] {
    let mut inner = [0x36_u8; 64];
    let mut outer = [0x5c_u8; 64];
    for (at, byte) in key.iter().enumerate() {
        inner[at] ^= byte;
        outer[at] ^= byte;
    }
    let first = Sha256::new()
        .chain_update(inner)
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(outer)
        .chain_update(first)
        .finalize()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_secret_proves() {
        let secret = secret_from(&[7; 32]);
        assert_eq!(secret.len(), SECRET_LENGTH);
        assert!(secret.bytes().all(|b| b.is_ascii_alphanumeric()));
        let stored = digest(&secret);
        assert!(proves(Some(secret.as_bytes()), &stored));
        assert!(!proves(Some(b"wrong"), &stored));
        assert!(!proves(Some(b""), &stored));
        assert!(!proves(None, &stored));
        assert!(!proves(Some(secret.as_bytes()), &stored[..31]));
        assert!(!proves(Some(&[b'a'; 257]), &digest(&"a".repeat(257))));
    }

    #[test]
    fn id_digests_keep_apps_and_uses_apart() {
        let key = [3; 32];
        let sender = id_digest(&key, "telegram", "sender", "42");
        assert_eq!(sender, id_digest(&key, "telegram", "sender", "42"));
        assert_ne!(sender, id_digest(&key, "telegram", "bot", "42"));
        assert_ne!(sender, id_digest(&key, "sms", "sender", "42"));
        assert_ne!(
            id_digest(&key, "a", "bc", "d"),
            id_digest(&key, "ab", "c", "d")
        );
    }

    #[test]
    fn an_id_digest_needs_the_key() {
        let one = id_digest(&[1; 32], "telegram", "sender", "42");
        assert_ne!(one, id_digest(&[2; 32], "telegram", "sender", "42"));
        assert_ne!(one, <[u8; 32]>::from(Sha256::digest(b"42")));
    }

    #[test]
    fn hmac_matches_rfc_4231() {
        // RFC 4231 test case 2 uses a 4-byte key; padded with zeros to 32 bytes it is the same
        // key for HMAC, since keys shorter than the block are zero-padded.
        let mut key = [0_u8; 32];
        key[..4].copy_from_slice(b"Jefe");
        let made = hmac(&key, b"what do ya want for nothing?");
        assert_eq!(
            hex::encode(made),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }
}
