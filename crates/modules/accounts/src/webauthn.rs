//! WebAuthn checks for passkeys, written natively on `ring` (no WebAuthn crate, no OpenSSL).
//!
//! Registration reads the attestation object (attestation `none`: the statement is not
//! verified), the authenticator data and the COSE public key; sign-in verifies an assertion's
//! signature over `authenticatorData || SHA-256(clientDataJSON)`. Both check the client data
//! type, origin and challenge, the relying-party id hash and the user-present and
//! user-verified flags. Supported keys: ES256 (-7), EdDSA with Ed25519 (-8) and RS256 (-257,
//! 2048 to 8192 bits).
use anyhow::{bail, ensure, Context, Result};
use ring::signature::{self, RsaPublicKeyComponents, UnparsedPublicKey};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use crate::cbor::{self, Cbor};

/// COSE algorithm numbers offered at registration, in order of preference.
pub(crate) const ALGORITHMS: [i64; 3] = [-7, -8, -257];
const ES256: i64 = -7;
const EDDSA: i64 = -8;
const RS256: i64 = -257;
const USER_PRESENT: u8 = 0x01;
const USER_VERIFIED: u8 = 0x04;
const BACKUP_ELIGIBLE: u8 = 0x08;
const BACKED_UP: u8 = 0x10;
const ATTESTED: u8 = 0x40;
const EXTENSIONS: u8 = 0x80;
/// Longest client data accepted.
const MAX_CLIENT_DATA: usize = 4096;
/// Longest credential id accepted (WebAuthn allows at most 1,023 bytes).
pub(crate) const MAX_CREDENTIAL_ID: usize = 1023;

/// What the relying party expects: its id (a host name) and the page origin.
pub(crate) struct Party<'a> {
    pub id: &'a str,
    pub host: &'a str,
    pub secure: bool,
}

/// A credential public key as stored (sealed) with the passkey.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PublicKey {
    Es256 { x: Vec<u8>, y: Vec<u8> },
    Ed25519 { x: Vec<u8> },
    Rs256 { n: Vec<u8>, e: Vec<u8> },
}

impl PublicKey {
    /// Read a COSE_Key map.
    pub(crate) fn from_cose(key: &Cbor) -> Result<Self> {
        let int = |label| key.int_key(label).and_then(Cbor::as_int);
        let bytes = |label| key.int_key(label).and_then(Cbor::as_bytes);
        let found = match (int(1), int(3)) {
            // EC2, P-256.
            (Some(2), Some(ES256)) if int(-1) == Some(1) => match (bytes(-2), bytes(-3)) {
                (Some(x), Some(y)) if x.len() == 32 && y.len() == 32 => Self::Es256 {
                    x: x.to_vec(),
                    y: y.to_vec(),
                },
                _ => bail!("unsupported passkey key"),
            },
            // OKP, Ed25519.
            (Some(1), Some(EDDSA)) if int(-1) == Some(6) => match bytes(-2) {
                Some(x) if x.len() == 32 => Self::Ed25519 { x: x.to_vec() },
                _ => bail!("unsupported passkey key"),
            },
            // RSA.
            (Some(3), Some(RS256)) => match (bytes(-1), bytes(-2)) {
                (Some(n), Some(e))
                    if (256..=1024).contains(&n.len()) && (1..=8).contains(&e.len()) =>
                {
                    Self::Rs256 {
                        n: n.to_vec(),
                        e: e.to_vec(),
                    }
                }
                _ => bail!("unsupported passkey key"),
            },
            _ => bail!("unsupported passkey key"),
        };
        Ok(found)
    }

    pub(crate) fn to_value(&self) -> Value {
        let hex = crate::address_lookup::hex;
        match self {
            Self::Es256 { x, y } => json!({"alg": ES256, "x": hex(x), "y": hex(y)}),
            Self::Ed25519 { x } => json!({"alg": EDDSA, "x": hex(x)}),
            Self::Rs256 { n, e } => json!({"alg": RS256, "n": hex(n), "e": hex(e)}),
        }
    }

    pub(crate) fn from_value(value: &Value) -> Result<Self> {
        let field = |name: &str| {
            value[name]
                .as_str()
                .and_then(unhex)
                .context("stored passkey key unreadable")
        };
        Ok(match value["alg"].as_i64() {
            Some(ES256) => Self::Es256 {
                x: field("x")?,
                y: field("y")?,
            },
            Some(EDDSA) => Self::Ed25519 { x: field("x")? },
            Some(RS256) => Self::Rs256 {
                n: field("n")?,
                e: field("e")?,
            },
            _ => bail!("stored passkey key unreadable"),
        })
    }

    /// Whether `signature` signs `message` with this key.
    pub(crate) fn verifies(&self, message: &[u8], signature: &[u8]) -> bool {
        match self {
            Self::Es256 { x, y } => {
                let mut point = Vec::with_capacity(65);
                point.push(0x04);
                point.extend_from_slice(x);
                point.extend_from_slice(y);
                UnparsedPublicKey::new(&signature::ECDSA_P256_SHA256_ASN1, point)
                    .verify(message, signature)
                    .is_ok()
            }
            Self::Ed25519 { x } => UnparsedPublicKey::new(&signature::ED25519, x)
                .verify(message, signature)
                .is_ok(),
            Self::Rs256 { n, e } => RsaPublicKeyComponents { n, e }
                .verify(&signature::RSA_PKCS1_2048_8192_SHA256, message, signature)
                .is_ok(),
        }
    }
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
        .collect()
}

/// Base64url without padding (WebAuthn's encoding for binary fields in JSON).
pub(crate) fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let word = chunk.iter().enumerate().fold(0u32, |word, (at, byte)| {
            word | u32::from(*byte) << (16 - 8 * at)
        });
        for at in 0..=chunk.len() {
            out.push(char::from(
                ALPHABET[((word >> (18 - 6 * at)) & 63) as usize],
            ));
        }
    }
    out
}

/// Decode base64url with or without padding; `None` for anything else.
pub(crate) fn from_base64url(text: &str) -> Option<Vec<u8>> {
    let text = text.trim_end_matches('=');
    if text.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() * 3 / 4);
    let (mut word, mut bits) = (0u32, 0u32);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' | b'+' => 62,
            b'_' | b'/' => 63,
            _ => return None,
        };
        word = (word << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((word >> bits) & 0xff).ok()?);
        }
    }
    Some(out)
}

/// The parts of the client data the checks use.
pub(crate) struct ClientData {
    pub challenge: Vec<u8>,
}

/// Read client data JSON and check its type and origin; returns the challenge it carries.
pub(crate) fn client_data(raw: &[u8], kind: &str, party: &Party<'_>) -> Result<ClientData> {
    ensure!(raw.len() <= MAX_CLIENT_DATA, "client data too long");
    let value: Value = serde_json::from_slice(raw).context("client data unreadable")?;
    ensure!(value["type"] == kind, "wrong ceremony type");
    ensure!(
        value["crossOrigin"].is_null() || value["crossOrigin"] == false,
        "cross-origin ceremony"
    );
    let origin = value["origin"].as_str().unwrap_or_default();
    ensure!(
        !origin.is_empty() && crate::valid_origin(Some(origin), party.host, party.secure),
        "wrong origin"
    );
    let challenge = value["challenge"]
        .as_str()
        .and_then(from_base64url)
        .filter(|challenge| (16..=64).contains(&challenge.len()))
        .context("challenge unreadable")?;
    Ok(ClientData { challenge })
}

/// Authenticator data.
pub(crate) struct AuthenticatorData {
    pub flags: u8,
    pub sign_count: u32,
    /// Present at registration: the new credential's id and public key.
    pub credential: Option<(Vec<u8>, PublicKey)>,
}

impl AuthenticatorData {
    pub(crate) fn backup_eligible(&self) -> bool {
        self.flags & BACKUP_ELIGIBLE != 0
    }

    pub(crate) fn backed_up(&self) -> bool {
        self.flags & BACKED_UP != 0
    }
}

/// Read authenticator data and check the relying-party id hash and the UP and UV flags.
pub(crate) fn authenticator_data(raw: &[u8], party: &Party<'_>) -> Result<AuthenticatorData> {
    ensure!(
        (37..=cbor::MAX_INPUT).contains(&raw.len()),
        "authenticator data length"
    );
    ensure!(
        raw[..32] == Sha256::digest(party.id.as_bytes())[..],
        "wrong relying party"
    );
    let flags = raw[32];
    ensure!(
        flags & USER_PRESENT != 0 && flags & USER_VERIFIED != 0,
        "user presence and verification required"
    );
    let sign_count = u32::from_be_bytes(raw[33..37].try_into()?);
    let mut rest = &raw[37..];
    let mut credential = None;
    if flags & ATTESTED != 0 {
        ensure!(rest.len() >= 18, "attested data truncated");
        let length = usize::from(u16::from_be_bytes([rest[16], rest[17]]));
        ensure!(
            (16..=MAX_CREDENTIAL_ID).contains(&length) && rest.len() >= 18 + length,
            "credential id length"
        );
        let id = rest[18..18 + length].to_vec();
        let (key, used) = cbor::decode_prefix(&rest[18 + length..])?;
        credential = Some((id, PublicKey::from_cose(&key)?));
        rest = &rest[18 + length + used..];
    }
    if flags & EXTENSIONS != 0 {
        let (extensions, used) = cbor::decode_prefix(rest)?;
        ensure!(matches!(extensions, Cbor::Map(_)), "extensions not a map");
        rest = &rest[used..];
    }
    ensure!(rest.is_empty(), "authenticator data has trailing bytes");
    Ok(AuthenticatorData {
        flags,
        sign_count,
        credential,
    })
}

/// A checked registration: the new credential and its authenticator data.
pub(crate) struct Registration {
    pub id: Vec<u8>,
    pub key: PublicKey,
    pub data: AuthenticatorData,
}

/// Check a registration response (after its challenge was found and used): the attestation
/// object's authenticator data must name `party`, carry UP and UV and a new credential.
pub(crate) fn registration(attestation_object: &[u8], party: &Party<'_>) -> Result<Registration> {
    let object = cbor::decode(attestation_object)?;
    ensure!(
        object.text_key("fmt").and_then(Cbor::as_text).is_some(),
        "attestation format missing"
    );
    let raw = object
        .text_key("authData")
        .and_then(Cbor::as_bytes)
        .context("authenticator data missing")?;
    let mut data = authenticator_data(raw, party)?;
    let (id, key) = data.credential.take().context("no new credential")?;
    Ok(Registration { id, key, data })
}

/// Check an assertion's authenticator data and signature with the stored `key`.
pub(crate) fn assertion(
    authenticator: &[u8],
    client_data_json: &[u8],
    signature: &[u8],
    key: &PublicKey,
    party: &Party<'_>,
) -> Result<AuthenticatorData> {
    let data = authenticator_data(authenticator, party)?;
    ensure!(data.credential.is_none(), "unexpected credential data");
    let mut message = authenticator.to_vec();
    message.extend_from_slice(&Sha256::digest(client_data_json));
    ensure!(
        key.verifies(&message, signature),
        "signature does not verify"
    );
    Ok(data)
}

/// Whether a sign count went backwards (both non-zero and the new one not larger): the
/// passkey may have been copied.
pub(crate) fn count_regressed(stored: u32, new: u32) -> bool {
    stored != 0 && new != 0 && new <= stored
}

#[cfg(test)]
mod tests {
    use super::*;

    fn party() -> Party<'static> {
        Party {
            id: "localhost",
            host: "localhost:5000",
            secure: false,
        }
    }

    #[test]
    fn base64url_round_trips() {
        for length in 0..40 {
            let bytes: Vec<u8> = (0..length).map(|n| (n * 37 + 11) as u8).collect();
            assert_eq!(from_base64url(&base64url(&bytes)).unwrap(), bytes);
        }
        assert_eq!(base64url(b"\xfb\xff"), "-_8");
        assert!(from_base64url("a").is_none());
        assert!(from_base64url("ab!d").is_none());
    }

    // Published vectors from py_webauthn's tests (duo-labs/py_webauthn,
    // tests/test_verify_authentication_response.py): public keys, client data, authenticator
    // data and signatures only; relying party `localhost`, origin `http://localhost:5000`.
    const RS256_KEY: &str = "pAEDAzkBACBZAQDfV20epzvQP-HtcdDpX-cGzdOxy73WQEvsU7Dnr9UWJophEfpngouvgnRLXaEUn_d8HGkp_HIx8rrpkx4BVs6X_B6ZjhLlezjIdJbLbVeb92BaEsmNn1HW2N9Xj2QM8cH-yx28_vCjf82ahQ9gyAr552Bn96G22n8jqFRQKdVpO-f-bvpvaP3IQ9F5LCX7CUaxptgbog1SFO6FI6ob5SlVVB00lVXsaYg8cIDZxCkkENkGiFPgwEaZ7995SCbiyCpUJbMqToLMgojPkAhWeyktu7TlK6UBWdJMHc3FPAIs0lH_2_2hKS-mGI1uZAFVAfW1X-mzKL0czUm2P1UlUox7IUMBAAE";
    const RS256_AUTHENTICATOR: &str = "SZYN5YgOjGh0NBcPZHZgW4_krrmihjLHmVzzuoMdl2MFAAAAAQ";
    const RS256_CLIENT: &str = "eyJ0eXBlIjoid2ViYXV0aG4uZ2V0IiwiY2hhbGxlbmdlIjoiaVBtQWkxUHAxWEw2b0FncTNQV1p0WlBuWmExekZVRG9HYmFRMF9LdlZHMWxGMnMzUnRfM280dVN6Y2N5MHRtY1RJcFRUVDRCVTFULUk0bWFhdm5kalEiLCJvcmlnaW4iOiJodHRwOi8vbG9jYWxob3N0OjUwMDAiLCJjcm9zc09yaWdpbiI6ZmFsc2V9";
    const RS256_SIGNATURE: &str = "iOHKX3erU5_OYP_r_9HLZ-CexCE4bQRrxM8WmuoKTDdhAnZSeTP0sjECjvjfeS8MJzN1ArmvV0H0C3yy_FdRFfcpUPZzdZ7bBcmPh1XPdxRwY747OrIzcTLTFQUPdn1U-izCZtP_78VGw9pCpdMsv4CUzZdJbEcRtQuRS03qUjqDaovoJhOqEBmxJn9Wu8tBi_Qx7A33RbYjlfyLm_EDqimzDZhyietyop6XUcpKarKqVH0M6mMrM5zTjp8xf3W7odFCadXEJg-ERZqFM0-9Uup6kJNLbr6C5J4NDYmSm3HCSA6lp2iEiMPKU8Ii7QZ61kybXLxsX4w4Dm3fOLjmDw";
    // The same suite's EC2 vector: the authenticator did not verify the user (flags 0x01).
    const ES256_UNVERIFIED_KEY: &str = "pQECAyYgASFYIIeDTe-gN8A-zQclHoRnGFWN8ehM1b7yAsa8I8KIvmplIlgg4nFGT5px8o6gpPZZhO01wdy9crDSA_Ngtkx0vGpvPHI";
    const ES256_UNVERIFIED_AUTHENTICATOR: &str =
        "SZYN5YgOjGh0NBcPZHZgW4_krrmihjLHmVzzuoMdl2MBAAAATg";

    fn b(text: &str) -> Vec<u8> {
        from_base64url(text).unwrap()
    }

    #[test]
    fn a_published_rs256_assertion_verifies_and_any_change_is_refused() {
        let key = PublicKey::from_cose(&cbor::decode(&b(RS256_KEY)).unwrap()).unwrap();
        assert_eq!(key.to_value()["alg"], RS256);
        assert_eq!(PublicKey::from_value(&key.to_value()).unwrap(), key);
        let client = b(RS256_CLIENT);
        let checked = client_data(&client, "webauthn.get", &party()).unwrap();
        assert_eq!(
            base64url(&checked.challenge),
            "iPmAi1Pp1XL6oAgq3PWZtZPnZa1zFUDoGbaQ0_KvVG1lF2s3Rt_3o4uSzccy0tmcTIpTTT4BU1T-I4maavndjQ"
        );
        let authenticator = b(RS256_AUTHENTICATOR);
        let signature = b(RS256_SIGNATURE);
        let data = assertion(&authenticator, &client, &signature, &key, &party()).unwrap();
        assert_eq!(data.sign_count, 1);
        // An altered signature, authenticator data or client data does not verify.
        let mut bad = signature.clone();
        bad[10] ^= 1;
        assert!(assertion(&authenticator, &client, &bad, &key, &party()).is_err());
        let mut changed = authenticator.clone();
        changed[36] ^= 1;
        assert!(assertion(&changed, &client, &signature, &key, &party()).is_err());
        let mut other = client.clone();
        let last = other.len() - 2;
        other[last] = b' ';
        assert!(assertion(&authenticator, &other, &signature, &key, &party()).is_err());
        // Another relying party or origin is refused.
        let elsewhere = Party {
            id: "example.com",
            host: "localhost:5000",
            secure: false,
        };
        assert!(assertion(&authenticator, &client, &signature, &key, &elsewhere).is_err());
        let https_only = Party {
            id: "localhost",
            host: "localhost:5000",
            secure: true,
        };
        assert!(client_data(&client, "webauthn.get", &https_only).is_err());
        assert!(client_data(&client, "webauthn.create", &party()).is_err());
    }

    #[test]
    fn a_published_assertion_without_user_verification_is_refused() {
        let key = PublicKey::from_cose(&cbor::decode(&b(ES256_UNVERIFIED_KEY)).unwrap()).unwrap();
        assert_eq!(key.to_value()["alg"], ES256);
        let error = authenticator_data(&b(ES256_UNVERIFIED_AUTHENTICATOR), &party())
            .err()
            .unwrap();
        assert!(error.to_string().contains("verification"));
    }

    #[test]
    fn unsupported_keys_are_refused() {
        let key = |entries: Vec<(i64, Cbor)>| {
            Cbor::Map(
                entries
                    .into_iter()
                    .map(|(k, v)| (Cbor::Int(k), v))
                    .collect(),
            )
        };
        let thirty_two = Cbor::Bytes(vec![7; 32]);
        // P-384 curve, short x, RSA too short, unknown algorithm.
        for refused in [
            key(vec![
                (1, Cbor::Int(2)),
                (3, Cbor::Int(-7)),
                (-1, Cbor::Int(2)),
                (-2, thirty_two.clone()),
                (-3, thirty_two.clone()),
            ]),
            key(vec![
                (1, Cbor::Int(1)),
                (3, Cbor::Int(-8)),
                (-1, Cbor::Int(6)),
                (-2, Cbor::Bytes(vec![7; 31])),
            ]),
            key(vec![
                (1, Cbor::Int(3)),
                (3, Cbor::Int(-257)),
                (-1, Cbor::Bytes(vec![7; 128])),
                (-2, Cbor::Bytes(vec![1, 0, 1])),
            ]),
            key(vec![
                (1, Cbor::Int(2)),
                (3, Cbor::Int(-35)),
                (-1, Cbor::Int(1)),
                (-2, thirty_two.clone()),
                (-3, thirty_two),
            ]),
        ] {
            assert!(PublicKey::from_cose(&refused).is_err());
        }
    }

    #[test]
    fn sign_counts_must_rise_unless_one_is_zero() {
        assert!(!count_regressed(0, 0));
        assert!(!count_regressed(0, 5));
        assert!(!count_regressed(5, 0));
        assert!(!count_regressed(5, 6));
        assert!(count_regressed(5, 5));
        assert!(count_regressed(5, 4));
    }
}
