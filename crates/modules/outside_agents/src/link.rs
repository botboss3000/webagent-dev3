//! The link an outside agent hands to its person, and what the page behind it is told.
use serde_json::json;
use sha2::{Digest, Sha256};

/// A link works once, for an hour.
pub const LINK_SECONDS: i64 = 60 * 60;
/// An opened page works for an hour, or until a newer link of the chat is opened.
pub const PAGE_SECONDS: i64 = 60 * 60;
/// Links one request may have: enough for a client that reads its task for a whole day.
pub const LINKS_PER_REQUEST: i64 = 24;
/// After this long an opened link may have been lost with its page, so a new one is made.
pub const REOPEN_AFTER: i64 = 5 * 60;
/// What every page credential starts with; no other bearer token of the app does.
pub const PAGE_PREFIX: &str = "wahp_";

/// Whom a link lets in.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Who {
    /// A visitor has no sign-in: the link itself opens the chat.
    Visitor,
    /// A person with an account signs in; the link only names the chat.
    Account,
}

impl Who {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Visitor => "visitor",
            Self::Account => "account",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        [Self::Visitor, Self::Account]
            .into_iter()
            .find(|who| who.as_str() == value)
    }
}

/// Why a link opens nothing.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkRefusal {
    /// Never made here, or changed on its way.
    Unknown,
    /// Its hour is over, or a newer link of the request replaced it.
    Expired,
    Used(Who),
    /// The person already answered, or the request ended by itself.
    Settled {
        answered: bool,
    },
    ConnectionEnded,
}

impl LinkRefusal {
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Unknown => "link_unknown",
            Self::Expired => "link_expired",
            Self::Used(_) => "link_used",
            Self::Settled { .. } => "request_settled",
            Self::ConnectionEnded => "connection_ended",
        }
    }

    #[must_use]
    pub fn status(self) -> u16 {
        match self {
            Self::Unknown => 404,
            Self::Settled { .. } => 409,
            Self::Expired | Self::Used(_) | Self::ConnectionEnded => 410,
        }
    }

    /// The sentence the page shows.
    #[must_use]
    pub fn text(self) -> &'static str {
        match self {
            Self::Unknown => "This link is not valid. Ask your assistant for a new one.",
            Self::Expired => "This link has expired. Ask your assistant for a new one.",
            Self::Used(Who::Visitor) => {
                "This link was already used. Ask your assistant for a new one."
            }
            Self::Used(Who::Account) => {
                "This link was already used. The chat is in your chat list."
            }
            Self::Settled { answered: true } => {
                "This was already answered. Go back to your assistant."
            }
            Self::Settled { answered: false } => "This request is no longer needed.",
            Self::ConnectionEnded => "This assistant is no longer connected.",
        }
    }
}

/// HMAC-SHA256 (RFC 2104) with a 32-byte key.
fn hmac(key: &[u8; 32], message: &[u8]) -> [u8; 32] {
    let pad = |byte: u8| {
        let mut block = [byte; 64];
        for (slot, key) in block.iter_mut().zip(key) {
            *slot ^= key;
        }
        block
    };
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(message)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

/// What a link's token is made from.
#[derive(Clone, Copy, Debug)]
pub struct LinkFacts<'a> {
    pub link_id: &'a str,
    pub user_id: &'a str,
    pub session_id: &'a str,
    pub request_id: &'a str,
    pub expires_at: i64,
}

/// The token of a link: always the same for the same link, so a caller that asks again gets
/// the link it already has while only a digest of it is stored.
#[must_use]
pub fn link_token(key: &[u8; 32], facts: &LinkFacts<'_>) -> String {
    let message = json!([
        "outside-agent-handover-v1",
        facts.link_id,
        facts.user_id,
        facts.session_id,
        facts.request_id,
        facts.expires_at
    ])
    .to_string();
    hex(&hmac(key, message.as_bytes()))
}

/// Lower-case hexadecimal digits.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut text, byte| {
        // Writing to a string cannot fail.
        let _ = write!(text, "{byte:02x}");
        text
    })
}

fn digits(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/// Whether `value` has the form of a link's token.
#[must_use]
pub fn is_link_token(value: &str) -> bool {
    digits(value)
}

/// Whether `value` has the form of a page credential.
#[must_use]
pub fn is_page_credential(value: &str) -> bool {
    value.strip_prefix(PAGE_PREFIX).is_some_and(digits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keyed_digest_matches_the_published_example() {
        // RFC 4231, test case 1, with its 20-byte key filled up with zeros as the RFC does.
        let mut key = [0; 32];
        key[..20].fill(0x0b);
        assert_eq!(
            hex(&hmac(&key, b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
    }

    #[test]
    fn a_token_stands_for_every_fact_of_its_link() {
        let facts = LinkFacts {
            link_id: "link",
            user_id: "user",
            session_id: "chat",
            request_id: "request",
            expires_at: 10,
        };
        let token = link_token(&[7; 32], &facts);
        assert!(is_link_token(&token));
        assert_eq!(token, link_token(&[7; 32], &facts));
        assert_ne!(token, link_token(&[8; 32], &facts));
        for changed in [
            LinkFacts {
                link_id: "x",
                ..facts
            },
            LinkFacts {
                user_id: "x",
                ..facts
            },
            LinkFacts {
                session_id: "x",
                ..facts
            },
            LinkFacts {
                request_id: "x",
                ..facts
            },
            LinkFacts {
                expires_at: 11,
                ..facts
            },
        ] {
            assert_ne!(token, link_token(&[7; 32], &changed), "{changed:?}");
        }
    }

    #[test]
    fn a_page_credential_is_no_link_and_no_widget_credential() {
        let digits = "a".repeat(64);
        let page = format!("{PAGE_PREFIX}{digits}");
        assert!(is_page_credential(&page) && !is_link_token(&page));
        assert!(is_link_token(&digits) && !is_page_credential(&digits));
        // The website widget takes bearer tokens of 72 characters.
        assert_ne!(page.len(), 72);
        for wrong in ["", "wahp_", &digits.to_uppercase(), &"g".repeat(64)] {
            assert!(
                !is_link_token(wrong) && !is_page_credential(wrong),
                "{wrong}"
            );
        }
    }

    #[test]
    fn every_refusal_has_its_own_code() {
        let all = [
            LinkRefusal::Unknown,
            LinkRefusal::Expired,
            LinkRefusal::Used(Who::Visitor),
            LinkRefusal::Settled { answered: true },
            LinkRefusal::ConnectionEnded,
        ];
        let codes: std::collections::BTreeSet<_> = all.iter().map(|one| one.code()).collect();
        assert_eq!(codes.len(), all.len());
        assert!(all.iter().all(|one| (400..500).contains(&one.status())));
        for who in [Who::Visitor, Who::Account] {
            assert_eq!(Who::parse(who.as_str()), Some(who));
        }
    }
}
