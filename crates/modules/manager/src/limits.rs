//! The limits of an agent's message review: what its owner set, the app's defaults for the rest,
//! and the reviews running now.
use crate::decision_settings::Settings;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

/// Every limit with a value: the app's defaults, the most an owner may choose, or what applies to
/// one agent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    /// Reviews of the agent running at the same time; further messages wait.
    pub at_once: u32,
    /// Failed reviews a day that do not use up one of a person's messages.
    pub failed_per_day: u32,
    /// Texts that are not messages (task edits, memories, `/compact`) reviewed for a person a day.
    pub texts_per_day: u32,
    /// Test messages a person may try on the settings page a day.
    pub tests_per_day: u32,
    /// Dictations of a reviewed person a model cleans up a day.
    pub tidies_per_day: u32,
    /// Characters of a reviewed person's message.
    pub message_chars: u32,
    /// Pictures with one message, and their size together.
    pub pictures: u32,
    pub picture_mb: u32,
    /// Seconds all review models together have for a verdict.
    pub seconds: u32,
    /// How sure the decision model must be, in percent, to accept or refuse by itself.
    pub accept_percent: u32,
    pub refuse_percent: u32,
    /// Earlier messages of the visitor, and as many replies, the reviewer sees.
    pub earlier: u32,
    /// Days the owner's list of reviewed messages goes back.
    pub keep_days: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            at_once: 20,
            failed_per_day: 10,
            texts_per_day: 200,
            tests_per_day: 200,
            tidies_per_day: 100,
            message_chars: 65_536,
            pictures: 8,
            picture_mb: 15,
            seconds: 38,
            accept_percent: 80,
            refuse_percent: 90,
            earlier: 4,
            keep_days: 30,
        }
    }
}

impl Limits {
    /// The highest values the app itself can hold, whatever the settings file says.
    pub const CEILING: Self = Self {
        at_once: 200,
        failed_per_day: 1_000,
        texts_per_day: 10_000,
        tests_per_day: 10_000,
        tidies_per_day: 10_000,
        message_chars: 65_536,
        pictures: 8,
        picture_mb: 15,
        seconds: 38,
        accept_percent: 100,
        refuse_percent: 100,
        earlier: 4,
        keep_days: 365,
    };
    /// The lowest useful values.
    const FLOOR: Self = Self {
        at_once: 1,
        failed_per_day: 0,
        texts_per_day: 0,
        tests_per_day: 1,
        tidies_per_day: 0,
        message_chars: 100,
        pictures: 1,
        picture_mb: 1,
        seconds: 10,
        accept_percent: 50,
        refuse_percent: 50,
        earlier: 0,
        keep_days: 1,
    };

    fn named(&self) -> [(&'static str, u32); 13] {
        [
            ("Reviews at once", self.at_once),
            ("Failed reviews not counted", self.failed_per_day),
            ("Other texts reviewed", self.texts_per_day),
            ("Test messages", self.tests_per_day),
            ("Dictations cleaned up", self.tidies_per_day),
            ("Longest message", self.message_chars),
            ("Pictures per message", self.pictures),
            ("Size of the pictures", self.picture_mb),
            ("Longest wait for a verdict", self.seconds),
            ("Certainty to accept", self.accept_percent),
            ("Certainty to refuse", self.refuse_percent),
            ("Earlier messages shown", self.earlier),
            ("Days the list goes back", self.keep_days),
        ]
    }

    /// Whether every value lies between the lowest useful one and `most`, and refusing never
    /// needs less certainty than accepting.
    pub fn check(&self, most: &Self) -> Result<()> {
        let low = Self::FLOOR.named();
        let high = most.named();
        for (index, (name, value)) in self.named().into_iter().enumerate() {
            let (low, high) = (low[index].1, high[index].1);
            if !(low..=high).contains(&value) {
                bail!("{name} must be from {low} to {high}");
            }
        }
        if self.refuse_percent < self.accept_percent {
            bail!("Certainty to refuse must be at least the certainty to accept");
        }
        Ok(())
    }
}

/// What an agent's owner chose; an empty one follows the app's default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Chosen {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at_once: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed_per_day: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub texts_per_day: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tests_per_day: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tidies_per_day: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_chars: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pictures: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picture_mb: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accept_percent: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refuse_percent: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub earlier: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keep_days: Option<u32>,
}

impl Chosen {
    /// The names of the limits, as stored.
    pub const KEYS: [&'static str; 13] = [
        "at_once",
        "failed_per_day",
        "texts_per_day",
        "tests_per_day",
        "tidies_per_day",
        "message_chars",
        "pictures",
        "picture_mb",
        "seconds",
        "accept_percent",
        "refuse_percent",
        "earlier",
        "keep_days",
    ];

    fn over(&self, base: &Limits) -> Limits {
        Limits {
            at_once: self.at_once.unwrap_or(base.at_once),
            failed_per_day: self.failed_per_day.unwrap_or(base.failed_per_day),
            texts_per_day: self.texts_per_day.unwrap_or(base.texts_per_day),
            tests_per_day: self.tests_per_day.unwrap_or(base.tests_per_day),
            tidies_per_day: self.tidies_per_day.unwrap_or(base.tidies_per_day),
            message_chars: self.message_chars.unwrap_or(base.message_chars),
            pictures: self.pictures.unwrap_or(base.pictures),
            picture_mb: self.picture_mb.unwrap_or(base.picture_mb),
            seconds: self.seconds.unwrap_or(base.seconds),
            accept_percent: self.accept_percent.unwrap_or(base.accept_percent),
            refuse_percent: self.refuse_percent.unwrap_or(base.refuse_percent),
            earlier: self.earlier.unwrap_or(base.earlier),
            keep_days: self.keep_days.unwrap_or(base.keep_days),
        }
    }

    /// Whether an owner may save these.
    pub fn check(&self, app: &Settings) -> Result<()> {
        self.over(&app.limits).check(&app.most)
    }

    /// What applies now. An administrator may have lowered the most since the owner saved, so
    /// values above it count as the most.
    #[must_use]
    pub fn applied(&self, app: &Settings) -> Limits {
        let (own, most) = (self.over(&app.limits), &app.most);
        let accept_percent = own.accept_percent.min(most.accept_percent);
        Limits {
            at_once: own.at_once.min(most.at_once),
            failed_per_day: own.failed_per_day.min(most.failed_per_day),
            texts_per_day: own.texts_per_day.min(most.texts_per_day),
            tests_per_day: own.tests_per_day.min(most.tests_per_day),
            tidies_per_day: own.tidies_per_day.min(most.tidies_per_day),
            message_chars: own.message_chars.min(most.message_chars),
            pictures: own.pictures.min(most.pictures),
            picture_mb: own.picture_mb.min(most.picture_mb),
            seconds: own.seconds.min(most.seconds),
            accept_percent,
            refuse_percent: own
                .refuse_percent
                .min(most.refuse_percent)
                .max(accept_percent),
            earlier: own.earlier.min(most.earlier),
            keep_days: own.keep_days.min(most.keep_days),
        }
    }
}

/// The limits that apply to review `record`, from the settings pinned with it.
#[must_use]
pub fn of(record: &serde_json::Value) -> Limits {
    crate::configuration::IncomingMessage::stored(&record["settings"])
        .unwrap_or_default()
        .limits
        .applied(&Settings::live())
}

/// Reviews running in this process, by agent, whichever queue started them.
static RUNNING: Mutex<Option<HashMap<String, u32>>> = Mutex::new(None);

/// One running review; its place is free again when this is dropped.
#[derive(Debug)]
pub struct Place(String);

impl Place {
    /// A place for a review of `agent`, or `None` while `limits.at_once` of them run or the app
    /// itself is at `app_at_once`.
    #[must_use]
    pub fn take(agent: &str, limits: &Limits, app_at_once: u32) -> Option<Self> {
        let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
        let running = running.get_or_insert_with(HashMap::new);
        let own = running.get(agent).copied().unwrap_or(0);
        if own >= limits.at_once || running.values().sum::<u32>() >= app_at_once {
            return None;
        }
        running.insert(agent.to_owned(), own + 1);
        Some(Self(agent.to_owned()))
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let mut running = RUNNING.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(running) = running.as_mut() {
            match running.get_mut(&self.0) {
                Some(own) if *own > 1 => *own -= 1,
                _ => {
                    running.remove(&self.0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_owner_chooses_within_what_the_administrator_allows() {
        let mut app = Settings::default();
        assert_eq!(Chosen::default().applied(&app), Limits::default());
        let more = Chosen {
            at_once: Some(50),
            ..Default::default()
        };
        assert_eq!(more.applied(&app).at_once, 50);
        more.check(&app).unwrap();
        app.most.at_once = 30;
        let refused = more.check(&app).unwrap_err().to_string();
        assert_eq!(refused, "Reviews at once must be from 1 to 30");
        // Saved before the administrator lowered it.
        assert_eq!(more.applied(&app).at_once, 30);
        for unsure in [
            Chosen {
                refuse_percent: Some(70),
                ..Default::default()
            },
            Chosen {
                accept_percent: Some(95),
                ..Default::default()
            },
        ] {
            assert!(unsure.check(&app).is_err());
            let applied = unsure.applied(&app);
            assert!(applied.refuse_percent >= applied.accept_percent);
        }
    }

    #[test]
    fn stored_names_are_the_fields() {
        let all = serde_json::to_value(Limits::default()).unwrap();
        let mut names: Vec<&str> = all
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let mut keys = Chosen::KEYS.to_vec();
        names.sort_unstable();
        keys.sort_unstable();
        assert_eq!(names, keys);
        serde_json::from_value::<Chosen>(all).unwrap();
        assert_eq!(
            serde_json::to_value(Chosen::default()).unwrap(),
            serde_json::json!({})
        );
    }

    #[test]
    fn a_busy_agent_leaves_places_to_others() {
        // Names of this test only: the count is shared by the whole process.
        let limits = Limits {
            at_once: 2,
            ..Default::default()
        };
        let first = Place::take("places-a", &limits, u32::MAX).unwrap();
        let _second = Place::take("places-a", &limits, u32::MAX).unwrap();
        assert!(Place::take("places-a", &limits, u32::MAX).is_none());
        assert!(Place::take("places-b", &limits, u32::MAX).is_some());
        assert!(Place::take("places-b", &limits, 2).is_none());
        drop(first);
        assert!(Place::take("places-a", &limits, u32::MAX).is_some());
    }
}
