//! Why a pass was refused.
use appcore_signed_token::Unreadable;

/// The one text the browser gets for every refused pass, whatever the reason.
pub const REFUSED: &str = "This sign-in was not accepted.";

/// The reason a pass was refused, for the owner's list only. Holds nothing from the pass.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    TooLarge,
    Malformed,
    Algorithm,
    CriticalHeader,
    KeyMissing,
    KeyUnknown,
    Signature,
    Audience,
    SubjectMissing,
    SubjectNotText,
    SubjectUnusable,
    Times,
    TooLongLived,
    NotYetValid,
    Expired,
}

impl From<Unreadable> for Refusal {
    fn from(error: Unreadable) -> Self {
        match error {
            Unreadable::TooLarge => Self::TooLarge,
            Unreadable::Malformed => Self::Malformed,
        }
    }
}

impl Refusal {
    /// Every reason, for the settings page and its tests.
    pub const ALL: [Self; 15] = [
        Self::TooLarge,
        Self::Malformed,
        Self::Algorithm,
        Self::CriticalHeader,
        Self::KeyMissing,
        Self::KeyUnknown,
        Self::Signature,
        Self::Audience,
        Self::SubjectMissing,
        Self::SubjectNotText,
        Self::SubjectUnusable,
        Self::Times,
        Self::TooLongLived,
        Self::NotYetValid,
        Self::Expired,
    ];

    /// The stable name stored in the owner's list.
    pub fn code(self) -> &'static str {
        match self {
            Self::TooLarge => "too_large",
            Self::Malformed => "malformed",
            Self::Algorithm => "algorithm",
            Self::CriticalHeader => "critical_header",
            Self::KeyMissing => "key_missing",
            Self::KeyUnknown => "key_unknown",
            Self::Signature => "signature",
            Self::Audience => "audience",
            Self::SubjectMissing => "subject_missing",
            Self::SubjectNotText => "subject_not_text",
            Self::SubjectUnusable => "subject_unusable",
            Self::Times => "times",
            Self::TooLongLived => "too_long_lived",
            Self::NotYetValid => "not_yet_valid",
            Self::Expired => "expired",
        }
    }

    /// What the owner reads, with what to change.
    pub fn explain(self) -> &'static str {
        match self {
            Self::TooLarge => "The pass is larger than 4 KB. Leave out what is not needed.",
            Self::Malformed => "This is not a complete signed pass (JWT).",
            Self::Algorithm => "The pass must be signed with HS256.",
            Self::CriticalHeader => "The pass uses a \"crit\" header, which is not supported.",
            Self::KeyMissing => "The pass does not name its key. Set the key ID (\"kid\").",
            Self::KeyUnknown => "The key ID (\"kid\") is not one of this connection's keys.",
            Self::Signature => "The signature does not match. Check that the secret is complete.",
            Self::Audience => "\"aud\" must be this connection's ID, as one text.",
            Self::SubjectMissing => "The pass does not say who the person is (\"sub\").",
            Self::SubjectNotText => "\"sub\" must be text. Turn a number into text first.",
            Self::SubjectUnusable => {
                "\"sub\" must be 1 to 128 characters, without spaces around it."
            }
            Self::Times => {
                "\"iat\" and \"exp\" must be whole numbers of seconds, \"exp\" the later one."
            }
            Self::TooLongLived => "The pass is valid for too long. Use 5 minutes.",
            Self::NotYetValid => "The pass is from the future. Check the server's clock.",
            Self::Expired => {
                "The pass had ended. Make a new one each time, and check the server's clock."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_has_its_own_code_and_text() {
        for (at, one) in Refusal::ALL.iter().enumerate() {
            for other in &Refusal::ALL[at + 1..] {
                assert_ne!(one.code(), other.code());
                assert_ne!(one.explain(), other.explain());
            }
            assert!(!REFUSED.contains(one.code()));
        }
    }
}
