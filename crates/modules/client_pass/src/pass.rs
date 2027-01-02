//! Checking one pass.
use crate::{key::valid_id, Key, Refusal, ValidLimits};
use appcore_signed_token::{shown_email, shown_name, some, Compact};
use ring::hmac;
use serde::Deserialize;
use serde_json::Value;
use std::fmt;

/// The largest pass that is looked at.
pub const MAX_PASS_BYTES: usize = 4096;
/// Characters of a customer ID at most.
const MAX_SUBJECT: usize = 128;

/// The claims that are read. A repeated one is refused by the parser; others, a role or a level
/// among them, are never looked at.
#[derive(Deserialize)]
struct Claims {
    sub: Option<Value>,
    aud: Option<Value>,
    iat: Option<Value>,
    exp: Option<Value>,
    #[serde(default, deserialize_with = "some")]
    nbf: Option<Value>,
    name: Option<Value>,
    email: Option<Value>,
}

/// The person a pass vouches for. All of it is the client's word: `name` and `email` are for
/// display only and never find, join or authorize anybody.
#[derive(Clone, Eq, PartialEq)]
pub struct Person {
    /// The client's own ID for the person, compared exactly.
    pub subject: String,
    pub name: Option<String>,
    /// Not a verified address.
    pub email: Option<String>,
    /// When the pass was made (Unix seconds, by the client's clock).
    issued_at: u64,
}

impl Person {
    /// When the credential given for this pass at `now` ends: counted from when the pass was
    /// made, so an old pass gives no extra time, and never from a time after `now`, so a client's
    /// clock that runs ahead gives none either.
    pub fn credential_end(&self, limits: &ValidLimits, now: u64) -> u64 {
        self.issued_at
            .min(now)
            .saturating_add(limits.credential_seconds)
    }
}

/// Shows no personal data.
impl fmt::Debug for Person {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Person")
            .field("issued_at", &self.issued_at)
            .finish_non_exhaustive()
    }
}

/// The key ID a pass names, to look it up among the live keys of the agent's own connection. It
/// proves nothing yet: anybody can make one up, so with a refusal only a key ID that is really
/// the connection's is stored, any other as unknown. Always 16 plain characters.
pub fn key_id(pass: &str) -> Result<String, Refusal> {
    let header = Compact::split(pass, MAX_PASS_BYTES)?.header()?;
    if header.algorithm() != Some("HS256") {
        return Err(Refusal::Algorithm);
    }
    if header.crit {
        return Err(Refusal::CriticalHeader);
    }
    match header.kid {
        Some(Value::String(id)) if valid_id(&id) => Ok(id),
        Some(_) => Err(Refusal::KeyUnknown),
        None => Err(Refusal::KeyMissing),
    }
}

/// The person `pass` vouches for at `now` (Unix seconds), when `key` signed it for its own
/// connection and it keeps to `limits`. The claims are read only once the signature holds.
pub fn check(pass: &str, key: &Key, limits: &ValidLimits, now: u64) -> Result<Person, Refusal> {
    if key_id(pass)? != key.id() {
        return Err(Refusal::KeyUnknown);
    }
    let compact = Compact::split(pass, MAX_PASS_BYTES)?;
    let signature = compact.signature()?;
    // The algorithm is fixed here; the header's was only compared with it.
    let secret = hmac::Key::new(hmac::HMAC_SHA256, key.secret().expose());
    hmac::verify(&secret, compact.signed(), &signature).map_err(|_| Refusal::Signature)?;

    let claims: Claims = compact.claims()?;
    if claims.aud.as_ref().and_then(Value::as_str) != Some(key.connection_id()) {
        return Err(Refusal::Audience);
    }
    let issued_at = times(&claims, limits, now)?;
    let subject = match claims.sub {
        Some(Value::String(subject)) => subject,
        Some(_) => return Err(Refusal::SubjectNotText),
        None => return Err(Refusal::SubjectMissing),
    };
    if subject.is_empty()
        || subject.chars().count() > MAX_SUBJECT
        || subject.trim() != subject
        || subject.chars().any(char::is_control)
    {
        return Err(Refusal::SubjectUnusable);
    }
    Ok(Person {
        subject,
        name: shown_name(claims.name),
        email: shown_email(claims.email),
        issued_at,
    })
}

/// Checks the pass's times at `now`; returns when it was made.
fn times(claims: &Claims, limits: &ValidLimits, now: u64) -> Result<u64, Refusal> {
    let seconds =
        |claim: &Option<Value>| claim.as_ref().and_then(Value::as_u64).ok_or(Refusal::Times);
    let (issued_at, end) = (seconds(&claims.iat)?, seconds(&claims.exp)?);
    if end <= issued_at {
        return Err(Refusal::Times);
    }
    if end - issued_at > limits.max_lifetime_seconds {
        return Err(Refusal::TooLongLived);
    }
    let latest_start = now.saturating_add(limits.clock_allowance_seconds);
    if issued_at > latest_start || (claims.nbf.is_some() && seconds(&claims.nbf)? > latest_start) {
        return Err(Refusal::NotYetValid);
    }
    if now >= end.saturating_add(limits.clock_allowance_seconds) {
        return Err(Refusal::Expired);
    }
    Ok(issued_at)
}

#[cfg(test)]
mod samples;
#[cfg(test)]
mod tests;
