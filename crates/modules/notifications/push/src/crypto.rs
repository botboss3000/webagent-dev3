//! Message encryption for one device (RFC 8291 with the `aes128gcm` coding of RFC 8188): a
//! fresh P-256 key and 16 random bytes of salt for every message, one record of 4096 bytes.
use anyhow::{anyhow, bail, Result};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM};
use ring::agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, ECDH_P256};
use ring::hkdf::{KeyType, Salt, HKDF_SHA256};
use ring::rand::{SecureRandom, SystemRandom};

/// The record size written in the header.
const RECORD_SIZE: u32 = 4096;
/// The largest text one record carries: 4096 bytes minus the 86-byte header, the 16-byte tag
/// and the padding delimiter (RFC 8291 section 4).
pub const MAX_TEXT: usize = 3993;

/// An HKDF output length.
struct Len(usize);

impl KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}

fn expand(prk: &ring::hkdf::Prk, info: &[&[u8]], out: &mut [u8]) -> Result<()> {
    prk.expand(info, Len(out.len()))
        .and_then(|okm| okm.fill(out))
        .map_err(|_| anyhow!("Key derivation failed"))
}

/// Encrypt `text` for the browser key `p256dh` (65 bytes) and secret `auth` (16 bytes): the
/// whole request body.
pub fn encrypt(p256dh: &[u8], auth: &[u8], text: &[u8]) -> Result<Vec<u8>> {
    let rng = SystemRandom::new();
    let private = EphemeralPrivateKey::generate(&ECDH_P256, &rng)
        .map_err(|_| anyhow!("Message key could not be made"))?;
    let public = private
        .compute_public_key()
        .map_err(|_| anyhow!("Message key could not be made"))?;
    let mut salt = [0u8; 16];
    rng.fill(&mut salt)
        .map_err(|_| anyhow!("Message salt could not be made"))?;
    agree_ephemeral(
        private,
        &UnparsedPublicKey::new(&ECDH_P256, p256dh),
        |shared| seal(shared, auth, p256dh, public.as_ref(), &salt, text),
    )
    .map_err(|_| anyhow!("The browser's key was refused"))?
}

/// Everything after the key agreement: `shared` is the ECDH secret of the sender's key
/// `sender` and the browser's key `p256dh`.
fn seal(
    shared: &[u8],
    auth: &[u8],
    p256dh: &[u8],
    sender: &[u8],
    salt: &[u8; 16],
    text: &[u8],
) -> Result<Vec<u8>> {
    if text.len() > MAX_TEXT {
        bail!("Notification text too long");
    }
    let mut ikm = [0u8; 32];
    expand(
        &Salt::new(HKDF_SHA256, auth).extract(shared),
        &[b"WebPush: info\0", p256dh, sender],
        &mut ikm,
    )?;
    let prk = Salt::new(HKDF_SHA256, salt).extract(&ikm);
    let mut key = [0u8; 16];
    expand(&prk, &[b"Content-Encoding: aes128gcm\0"], &mut key)?;
    let mut nonce = [0u8; 12];
    expand(&prk, &[b"Content-Encoding: nonce\0"], &mut nonce)?;
    let key = LessSafeKey::new(
        UnboundKey::new(&AES_128_GCM, &key).map_err(|_| anyhow!("Message key refused"))?,
    );
    let mut record = Vec::with_capacity(text.len() + 17);
    record.extend_from_slice(text);
    record.push(2);
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce),
        Aad::empty(),
        &mut record,
    )
    .map_err(|_| anyhow!("Message could not be encrypted"))?;
    let sender_len = u8::try_from(sender.len()).map_err(|_| anyhow!("Message key too long"))?;
    let mut body = Vec::with_capacity(21 + sender.len() + record.len());
    body.extend_from_slice(salt);
    body.extend_from_slice(&RECORD_SIZE.to_be_bytes());
    body.push(sender_len);
    body.extend_from_slice(sender);
    body.extend_from_slice(&record);
    Ok(body)
}

#[cfg(test)]
#[path = "crypto_tests.rs"]
mod tests;
