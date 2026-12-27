//! The one writer of `account_factors`: a person's authenticator-app secret (RFC 6238 TOTP:
//! HMAC-SHA-1, 6 digits, 30 s steps), a pending secret while it is being set up, and the
//! SHA-256 of each unused recovery code. The whole value is sealed; only the account id is
//! plain. Nothing here is ever returned after setup, and no administrator route reads it.
use anyhow::{anyhow, Result};
use rand::RngCore;
use ring::hmac;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::{SqliteConnection, SqlitePool};

/// Seconds per TOTP step.
pub(crate) const STEP_SECONDS: i64 = 30;
/// Recovery codes made at a time.
pub(crate) const RECOVERY_CODES: usize = 10;
const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const BASE32: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// Create the table in the application database.
pub(crate) async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS account_factors(user_id TEXT PRIMARY KEY,value BLOB NOT NULL)",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// The sealed factor value of `user_id`, if any.
pub(crate) async fn read(conn: &mut SqliteConnection, user_id: &str) -> Result<Option<Vec<u8>>> {
    Ok(
        sqlx::query_scalar("SELECT value FROM account_factors WHERE user_id=?")
            .bind(user_id)
            .fetch_optional(conn)
            .await?,
    )
}

/// Store the sealed factor value of `user_id`.
pub(crate) async fn write(conn: &mut SqliteConnection, user_id: &str, sealed: &[u8]) -> Result<()> {
    sqlx::query(
        "INSERT INTO account_factors(user_id,value) VALUES(?,?) \
         ON CONFLICT(user_id) DO UPDATE SET value=excluded.value",
    )
    .bind(user_id)
    .bind(sealed)
    .execute(conn)
    .await?;
    Ok(())
}

/// Remove every factor of `user_id`.
pub(crate) async fn remove(conn: &mut SqliteConnection, user_id: &str) -> Result<()> {
    sqlx::query("DELETE FROM account_factors WHERE user_id=?")
        .bind(user_id)
        .execute(conn)
        .await?;
    Ok(())
}

/// A new random 20-byte authenticator secret, as hex.
pub(crate) fn new_secret() -> String {
    let mut bytes = [0u8; 20];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    crate::address_lookup::hex(&bytes)
}

fn unhex(text: &str) -> Result<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|at| {
            text.get(at..at + 2)
                .and_then(|pair| u8::from_str_radix(pair, 16).ok())
                .ok_or_else(|| anyhow!("Unreadable authenticator secret"))
        })
        .collect()
}

/// RFC 4648 base32 without padding (what authenticator apps take).
pub(crate) fn base32(bytes: &[u8]) -> String {
    let mut out = String::new();
    let (mut buffer, mut bits) = (0u32, 0u32);
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(BASE32[((buffer >> bits) & 31) as usize]));
        }
    }
    if bits > 0 {
        out.push(char::from(BASE32[((buffer << (5 - bits)) & 31) as usize]));
    }
    out
}

/// The secret as people type it (groups of four) and as an `otpauth://` link.
pub(crate) fn presentation(secret_hex: &str) -> Result<(String, String)> {
    let encoded = base32(&unhex(secret_hex)?);
    let grouped = encoded
        .as_bytes()
        .chunks(4)
        .map(|chunk| String::from_utf8_lossy(chunk).into_owned())
        .collect::<Vec<_>>()
        .join(" ");
    let app = webagent_configuration::brand::name().replace(' ', "%20");
    let link = format!(
        "otpauth://totp/{app}?secret={encoded}&issuer={app}&algorithm=SHA1&digits=6&period=30"
    );
    Ok((grouped, link))
}

/// The 6-digit code of `secret` for TOTP step `step` (RFC 4226 dynamic truncation).
pub(crate) fn code_at(secret: &[u8], step: i64) -> String {
    let key = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, secret);
    let tag = hmac::sign(&key, &step.to_be_bytes());
    let tag = tag.as_ref();
    let offset = usize::from(tag[tag.len() - 1] & 0x0f);
    let value = (u32::from(tag[offset] & 0x7f) << 24)
        | (u32::from(tag[offset + 1]) << 16)
        | (u32::from(tag[offset + 2]) << 8)
        | u32::from(tag[offset + 3]);
    format!("{:06}", value % 1_000_000)
}

/// The step `code` matches at `now` (the current step or one either side) that is later than
/// `last_step`, so no step is ever accepted twice; `None` otherwise.
pub(crate) fn accepted_step(
    secret_hex: &str,
    code: &str,
    now: i64,
    last_step: Option<i64>,
) -> Result<Option<i64>> {
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Ok(None);
    }
    let secret = unhex(secret_hex)?;
    let current = now.div_euclid(STEP_SECONDS);
    Ok([current - 1, current, current + 1]
        .into_iter()
        .find(|step| last_step.is_none_or(|last| *step > last) && code_at(&secret, *step) == code))
}

/// Whether `code` matches a step at `now` (the current one or one either side) that is not
/// later than `last_step`: a right code that was already used.
pub(crate) fn used_step(
    secret_hex: &str,
    code: &str,
    now: i64,
    last_step: Option<i64>,
) -> Result<bool> {
    let Some(last) = last_step else {
        return Ok(false);
    };
    if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Ok(false);
    }
    let secret = unhex(secret_hex)?;
    let current = now.div_euclid(STEP_SECONDS);
    Ok([current - 1, current, current + 1]
        .into_iter()
        .any(|step| step <= last && code_at(&secret, step) == code))
}

/// New recovery codes (10 characters from a 32-letter alphabet, shown as `XXXXX-XXXXX`) and
/// the SHA-256 of each to keep.
pub(crate) fn new_recovery_codes() -> (Vec<String>, Vec<String>) {
    let mut shown = Vec::new();
    let mut kept = Vec::new();
    for _ in 0..RECOVERY_CODES {
        let mut bytes = [0u8; 10];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        let code: String = bytes
            .iter()
            .map(|byte| char::from(CODE_ALPHABET[usize::from(byte & 31)]))
            .collect();
        kept.push(recovery_digest(&code));
        shown.push(format!("{}-{}", &code[..5], &code[5..]));
    }
    (shown, kept)
}

/// The kept form of a recovery code as typed (case, spaces and dashes ignored).
pub(crate) fn recovery_digest(typed: &str) -> String {
    let normal: String = typed
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    crate::address_lookup::hex(&Sha256::digest(normal.as_bytes()))
}

/// Whether `value` (an unsealed factor value) has an enabled authenticator.
pub(crate) fn enabled(value: &Value) -> bool {
    value["totp"]["secret"].is_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totp_matches_rfc_6238_sha1_vectors() {
        // RFC 6238 appendix B, SHA-1 key "12345678901234567890" (8-digit values, last 6 here).
        let secret = b"12345678901234567890";
        assert_eq!(code_at(secret, 59 / 30), "287082");
        assert_eq!(code_at(secret, 1_111_111_109 / 30), "081804");
        assert_eq!(code_at(secret, 1_234_567_890 / 30), "005924");
    }

    #[test]
    fn steps_one_away_are_accepted_two_away_refused_and_none_twice() {
        let secret = new_secret();
        let bytes = unhex(&secret).unwrap();
        let now = 1_000_020;
        let step = now / STEP_SECONDS;
        let code = |s: i64| code_at(&bytes, s);
        assert_eq!(
            accepted_step(&secret, &code(step), now, None).unwrap(),
            Some(step)
        );
        assert_eq!(
            accepted_step(&secret, &code(step + 1), now, None).unwrap(),
            Some(step + 1)
        );
        assert_eq!(
            accepted_step(&secret, &code(step - 1), now, None).unwrap(),
            Some(step - 1)
        );
        assert_eq!(
            accepted_step(&secret, &code(step + 2), now, None).unwrap(),
            None
        );
        assert_eq!(
            accepted_step(&secret, &code(step - 2), now, None).unwrap(),
            None
        );
        // The same step (or an earlier one) is never accepted twice.
        assert_eq!(
            accepted_step(&secret, &code(step), now, Some(step)).unwrap(),
            None
        );
        assert_eq!(
            accepted_step(&secret, &code(step - 1), now, Some(step)).unwrap(),
            None
        );
        assert_eq!(
            accepted_step(&secret, &code(step + 1), now, Some(step)).unwrap(),
            Some(step + 1)
        );
        assert_eq!(accepted_step(&secret, "12345", now, None).unwrap(), None);
        assert_eq!(accepted_step(&secret, "abcdef", now, None).unwrap(), None);
    }

    #[test]
    fn base32_and_recovery_codes_have_their_shape() {
        assert_eq!(base32(b"foobar"), "MZXW6YTBOI");
        assert_eq!(base32(b"f"), "MY");
        let (shown, kept) = new_recovery_codes();
        assert_eq!((shown.len(), kept.len()), (RECOVERY_CODES, RECOVERY_CODES));
        assert!(shown
            .iter()
            .all(|code| code.len() == 11 && code.as_bytes()[5] == b'-'));
        assert_eq!(recovery_digest(&shown[0].to_lowercase()), kept[0]);
        assert_eq!(recovery_digest(&shown[0].replace('-', " ")), kept[0]);
        let (link_text, link) = presentation(&new_secret()).unwrap();
        let start = format!(
            "otpauth://totp/{}?secret=",
            webagent_configuration::brand::name()
        );
        assert!(link.starts_with(&start) && link_text.contains(' '));
    }
}
