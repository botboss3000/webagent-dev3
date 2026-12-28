//! Fixed tokens: a connection a signed-in person makes in the app, for an outside agent that takes
//! a token and has no sign-in of its own (docs/outside-agents/tokens.md).
use crate::ClientFacts;

const HOUR: i64 = 60 * 60;
const DAY: i64 = 24 * HOUR;
/// The end of a connection that has none: the last second of the year 9999, so that every
/// comparison with an end stays true without a case of its own.
pub const NO_END: i64 = 253_402_300_799;
/// Longest life in whole days, other than "forever".
const MOST_DAYS: i64 = 3650;
/// Longest time without use that can be chosen.
const MOST_UNUSED_DAYS: i64 = 365;
/// Longest name, in characters.
const MAX_NAME: usize = 60;
/// Begins the client id of a fixed token; a sign-in never gives one like it.
const CLIENT: &str = "token:";

/// How long a fixed token works.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Life {
    /// Seconds from its making; none is "forever".
    pub seconds: Option<i64>,
    /// Seconds without use after which it cancels itself; none is never.
    pub unused_after: Option<i64>,
}

impl Life {
    /// The chosen life; the words for the person when it is out of range.
    pub fn read(seconds: Option<i64>, unused_after: Option<i64>) -> Result<Self, &'static str> {
        if seconds.is_some_and(|seconds| !(HOUR..=MOST_DAYS * DAY).contains(&seconds)) {
            return Err("A token works for 1 hour to 3650 days, or forever.");
        }
        if unused_after.is_some_and(|after| !(DAY..=MOST_UNUSED_DAYS * DAY).contains(&after)) {
            return Err("Cancelling when unused takes 1 to 365 days, or is off.");
        }
        Ok(Self {
            seconds,
            unused_after,
        })
    }

    #[must_use]
    pub fn end(self, now: i64) -> i64 {
        self.seconds.map_or(NO_END, |seconds| now + seconds)
    }
}

/// The app a fixed token is for, as its person named it. `id` tells it from every other token,
/// also one of the same name. None for a name without a visible character, or a longer one.
#[must_use]
pub fn token_client(name: &str, id: &str) -> Option<ClientFacts> {
    let name = crate::client::shown_name(name);
    (!name.is_empty() && name.chars().count() <= MAX_NAME).then(|| ClientFacts {
        client_id: format!("{CLIENT}{id}"),
        host: name.clone(),
        name,
        return_host: String::new(),
        checked: true,
    })
}

impl ClientFacts {
    /// Whether this is the app of a fixed token. Its name is then what its person typed.
    #[must_use]
    pub fn by_token(&self) -> bool {
        self.client_id.starts_with(CLIENT)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_life_is_an_hour_to_ten_years_or_forever() {
        for seconds in [HOUR, DAY, 30 * DAY, 3650 * DAY] {
            let life = Life::read(Some(seconds), None).unwrap();
            assert_eq!(life.end(100), 100 + seconds);
        }
        assert_eq!(Life::read(None, Some(DAY)).unwrap().end(100), NO_END);
        for seconds in [i64::MIN, -1, 0, HOUR - 1, 3650 * DAY + 1, i64::MAX] {
            assert!(Life::read(Some(seconds), None).is_err(), "{seconds}");
        }
        for after in [i64::MIN, 0, DAY - 1, 365 * DAY + 1, i64::MAX] {
            assert!(Life::read(None, Some(after)).is_err(), "{after}");
        }
    }

    #[test]
    fn each_token_is_an_app_of_its_own_with_the_name_it_was_given() {
        let client = token_client(" Free\u{200b}buff\n", "1").unwrap();
        assert_eq!(
            (client.name.as_str(), client.host.as_str()),
            ("Freebuff", "Freebuff")
        );
        assert!(client.by_token());
        let other = token_client("Freebuff", "2").unwrap();
        assert_ne!(
            crate::client_key(&client, ""),
            crate::client_key(&other, "")
        );
        for name in ["", " \u{200b} ", &"x".repeat(MAX_NAME + 1)] {
            assert_eq!(token_client(name, "1"), None, "{name}");
        }
    }
}
