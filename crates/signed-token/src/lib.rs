//! The outer form of a compact signed token (a JWT): three base64url parts, header and claims as
//! JSON objects. Shared by the website pass and the sign-in at a client's own sign-in service.
//!
//! Reading proves nothing. The caller fixes the algorithm, finds the key, checks the signature
//! over [`Compact::signed`] and only then reads the claims.
mod shown;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

pub use shown::{shown_email, shown_name};

/// Why a text is not a token this crate reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unreadable {
    TooLarge,
    Malformed,
}

/// The header fields that are read. A repeated one is refused by the parser; others, a key or
/// a key address among them, are never looked at.
#[derive(Deserialize)]
pub struct Header {
    pub alg: Option<Value>,
    pub kid: Option<Value>,
    /// Whether the token has a `crit` field, whatever its value.
    #[serde(default, deserialize_with = "present")]
    pub crit: bool,
}

impl Header {
    /// The algorithm the header names, when it is a text.
    pub fn algorithm(&self) -> Option<&str> {
        self.alg.as_ref().and_then(Value::as_str)
    }
}

/// True for a field that is there, whatever its value.
fn present<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    IgnoredAny::deserialize(deserializer).map(|_| true)
}

/// Keeps a `null` apart from a field that is not there (`deserialize_with`, beside `default`).
pub fn some<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<Value>, D::Error> {
    Value::deserialize(deserializer).map(Some)
}

/// The three parts of a token, still encoded.
#[derive(Clone, Copy)]
pub struct Compact<'a> {
    token: &'a str,
    header: &'a str,
    claims: &'a str,
    signature: &'a str,
}

impl<'a> Compact<'a> {
    /// Splits `token`, which may have `most` bytes.
    pub fn split(token: &'a str, most: usize) -> Result<Self, Unreadable> {
        if token.len() > most {
            return Err(Unreadable::TooLarge);
        }
        let mut parts = token.split('.');
        match (parts.next(), parts.next(), parts.next(), parts.next()) {
            (Some(header), Some(claims), Some(signature), None) => Ok(Self {
                token,
                header,
                claims,
                signature,
            }),
            _ => Err(Unreadable::Malformed),
        }
    }

    pub fn header(&self) -> Result<Header, Unreadable> {
        object(&decode(self.header)?)
    }

    /// The claims as `T`. Only for a token whose signature holds.
    pub fn claims<T: DeserializeOwned>(&self) -> Result<T, Unreadable> {
        object(&decode(self.claims)?)
    }

    pub fn signature(&self) -> Result<Vec<u8>, Unreadable> {
        decode(self.signature)
    }

    /// The bytes the signature is over.
    pub fn signed(&self) -> &'a [u8] {
        &self.token.as_bytes()[..self.header.len() + 1 + self.claims.len()]
    }
}

/// The bytes of one part. Padding, other alphabets and left-over bits are refused, so each part
/// has exactly one spelling.
fn decode(part: &str) -> Result<Vec<u8>, Unreadable> {
    URL_SAFE_NO_PAD
        .decode(part)
        .map_err(|_| Unreadable::Malformed)
}

/// `bytes` as a JSON object, after white space if there is any. The parser would also take the
/// fields from a list, in order.
pub fn object<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, Unreadable> {
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return Err(Unreadable::Malformed);
    }
    serde_json::from_slice(bytes).map_err(|_| Unreadable::Malformed)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    #[derive(Debug, Deserialize)]
    struct Claims {
        sub: Option<Value>,
        #[serde(default, deserialize_with = "some")]
        nbf: Option<Value>,
    }

    fn token(header: &str, claims: &str) -> String {
        let part = |text: &str| URL_SAFE_NO_PAD.encode(text);
        format!("{}.{}.{}", part(header), part(claims), part("sig"))
    }

    #[test]
    fn the_parts_are_read_as_they_are() {
        let text = token(r#"{"alg":"X","kid":"k"}"#, r#"{"sub":"7"}"#);
        let compact = Compact::split(&text, text.len()).unwrap();
        let header = compact.header().unwrap();
        assert_eq!(header.algorithm(), Some("X"));
        assert_eq!(header.kid, Some("k".into()));
        assert!(!header.crit);
        let claims: Claims = compact.claims().unwrap();
        assert_eq!((claims.sub, claims.nbf), (Some("7".into()), None));
        assert_eq!(compact.signature().unwrap(), b"sig");
        assert_eq!(
            compact.signed(),
            text.rsplit_once('.').unwrap().0.as_bytes()
        );
        let larger = Compact::split(&text, text.len() - 1).err();
        assert_eq!(larger, Some(Unreadable::TooLarge));
    }

    #[test]
    fn an_empty_field_is_not_a_missing_one() {
        let text = token(r#"{"alg":null,"crit":null}"#, r#"{"nbf":null}"#);
        let compact = Compact::split(&text, 4096).unwrap();
        let header = compact.header().unwrap();
        assert!(header.crit && header.algorithm().is_none());
        let claims: Claims = compact.claims().unwrap();
        assert_eq!((claims.sub, claims.nbf), (None, Some(Value::Null)));
    }

    #[test]
    fn anything_but_three_json_objects_is_refused() {
        for text in ["", ".", "a.b", "a.b.c.d"] {
            assert!(Compact::split(text, 4096).is_err(), "{text}");
        }
        for claims in [
            "",
            "null",
            "[]",
            r#"["7",1]"#,
            "{",
            "{} {}",
            r#"{"sub":1,"sub":2}"#,
        ] {
            let text = token("{}", claims);
            let read = Compact::split(&text, 4096).unwrap().claims::<Claims>();
            assert_eq!(read.err(), Some(Unreadable::Malformed), "{claims}");
        }
    }

    #[test]
    fn white_space_may_stand_before_an_object_and_nothing_else() {
        for text in ["{\"sub\":1}", " \r\n\t{\"sub\":1}"] {
            assert!(object::<Claims>(text.as_bytes()).is_ok(), "{text:?}");
        }
        for text in [" [1,2]", "\u{c}{}", "\u{feff}{}", "x{}", " "] {
            let read = object::<Claims>(text.as_bytes());
            assert_eq!(read.err(), Some(Unreadable::Malformed), "{text:?}");
        }
    }

    #[test]
    fn a_part_has_exactly_one_spelling() {
        assert_eq!(decode("eA").unwrap(), b"x");
        for part in ["eA==", "eB", "e", "e+", " eA", "eA\n"] {
            assert_eq!(decode(part), Err(Unreadable::Malformed), "{part:?}");
        }
    }
}
