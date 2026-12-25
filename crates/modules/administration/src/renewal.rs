//! When the job renewal watcher sends a broker lease for one stored renewal record
//! (`administrator_host:<sid>`, written when a long build call is admitted).
//!
//! The watcher passes every 5 s and checks each record's authority on every pass, revoking at
//! once when it changed; only the lease call itself is spaced out. A record whose last lease
//! renewed at least one job renews every `renew_seconds`; one whose last lease renewed nothing
//! renews every `idle_renew_seconds`, which still keeps the session's open broker tasks owned
//! (the broker refreshes them on each lease; it orphans a task after 300 s without one). A
//! changed record (a new build call) is due at once. 12-21: one lease per record every 5 s for
//! every user was ~4.8 broker calls a second, 18 % of the broker lock's time.
use anyhow::{bail, Result};
use serde_json::{json, Value};

/// Live settings, relative to the checkout.
pub const LIVE_CONFIG: &str = "config/administration/job-renewal.json";
const MAX_BYTES: u64 = 4096;
/// The broker lease one renewal grants (seconds); the host crate's `LEASE_SECONDS`.
pub const LEASE_SECONDS: u64 = 180;

/// How often a renewal record's lease is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    /// Seconds between leases while the last lease renewed a job: at least three per lease.
    pub renew_seconds: u64,
    /// Seconds between leases while the last lease renewed nothing. At most two thirds of a
    /// lease, so a job that starts without the record changing still renews before it lapses.
    pub idle_renew_seconds: u64,
}

impl Config {
    /// Parse and bound the settings file.
    ///
    /// # Errors
    /// Malformed JSON, an unknown key, or a value outside its bounds.
    pub fn parse(bytes: &[u8]) -> Result<Self> {
        let value: Value = serde_json::from_slice(bytes)?;
        let Some(object) = value.as_object() else {
            bail!("job renewal settings must be an object");
        };
        const KEYS: [&str; 4] = [
            "_instructions",
            "schema_version",
            "renew_seconds",
            "idle_renew_seconds",
        ];
        if object.keys().any(|key| !KEYS.contains(&key.as_str())) {
            bail!("Unknown job renewal setting");
        }
        if value["schema_version"] != 1 {
            bail!("schema_version must be 1");
        }
        let renew_seconds = value["renew_seconds"]
            .as_u64()
            .filter(|n| (5..=LEASE_SECONDS / 3).contains(n))
            .ok_or_else(|| anyhow::anyhow!("renew_seconds must be 5 to {}", LEASE_SECONDS / 3))?;
        let idle_renew_seconds = value["idle_renew_seconds"]
            .as_u64()
            .filter(|n| (renew_seconds..=LEASE_SECONDS * 2 / 3).contains(n))
            .ok_or_else(|| {
                anyhow::anyhow!(
                    "idle_renew_seconds must be renew_seconds to {}",
                    LEASE_SECONDS * 2 / 3
                )
            })?;
        Ok(Self {
            renew_seconds,
            idle_renew_seconds,
        })
    }

    /// The live settings; the shipped file's values when it is missing or invalid.
    #[must_use]
    pub fn live() -> Self {
        webagent_configuration::live::parsed(LIVE_CONFIG, MAX_BYTES, Self::parse)
            .unwrap_or_else(|_| Self::shipped())
    }

    fn shipped() -> Self {
        Self::parse(include_bytes!(
            "../../../../config/administration/job-renewal.json"
        ))
        .expect("shipped job renewal file is valid")
    }
}

/// Whether a lease is due for `record` at `now`, given the state saved after its last lease.
#[must_use]
pub fn due(state: Option<&Value>, record: &Value, now: u64, config: &Config) -> bool {
    let Some(state) = state else {
        return true;
    };
    let Some(at) = state["at"].as_u64() else {
        return true;
    };
    if state["record"] != *record {
        return true;
    }
    let period = if state["idle"] == true {
        config.idle_renew_seconds
    } else {
        config.renew_seconds
    };
    now.saturating_sub(at) >= period
}

/// How long a revoke the broker has not confirmed is tried again. An app job's permission lasts
/// about 4 hours without a lease (`RELEASE_LEASE_SECONDS` in the broker), again from its start.
pub const REVOKE_FOR_SECONDS: u64 = 24 * 3600;
/// The longest wait between two tries of a revoke (seconds).
const REVOKE_WAIT_SECONDS: u64 = 60;

/// Mark `record`'s build permission as withdrawn at `now`. The mark is saved before the broker
/// is told and stays until the broker confirms (#548); a marked record is never leased again,
/// even when the permission comes back.
pub fn withdraw(record: &mut Value, reason: &str, now: u64) {
    record["revoke"] = json!({"reason":reason,"since":now,"tries":0,"next_at":now});
}

/// Whether `record`'s permission was withdrawn and the broker has not confirmed it yet.
#[must_use]
pub fn withdrawn(record: &Value) -> bool {
    !record["revoke"].is_null()
}

/// Whether a withdrawn record's next revoke is due.
#[must_use]
pub fn revoke_due(record: &Value, now: u64) -> bool {
    now >= record["revoke"]["next_at"].as_u64().unwrap_or(0)
}

/// Count a revoke the broker did not confirm: the next one follows after 5 s, doubling up to
/// a minute. False once the tries have lasted [`REVOKE_FOR_SECONDS`].
pub fn revoke_failed(record: &mut Value, now: u64) -> bool {
    let tries = record["revoke"]["tries"].as_u64().unwrap_or(0);
    let wait = (5u64 << tries.min(4)).min(REVOKE_WAIT_SECONDS);
    record["revoke"]["tries"] = json!(tries + 1);
    record["revoke"]["next_at"] = json!(now + wait);
    now.saturating_sub(record["revoke"]["since"].as_u64().unwrap_or(0)) < REVOKE_FOR_SECONDS
}

/// The renewal records one pass leases at most before dropping idle ones (per user).
pub const CAP: usize = 32;

/// The state to save after a lease sent at `now` for `record` that renewed `updated` jobs.
/// `idle_since` is when the record's leases started renewing nothing (kept across idle leases of
/// the same record), so the cap drops the record idle longest.
#[must_use]
pub fn sent(record: &Value, now: u64, updated: u64, previous: Option<&Value>) -> Value {
    if updated > 0 {
        return json!({"record":record,"at":now,"idle":false});
    }
    let since = previous
        .filter(|p| p["idle"] == true && p["record"] == *record)
        .and_then(|p| p["idle_since"].as_u64())
        .unwrap_or(now);
    json!({"record":record,"at":now,"idle":true,"idle_since":since})
}

/// The sessions whose records to drop so at most `cap` remain: only records whose last lease
/// renewed nothing, idle longest first. A record that renewed a job in its last lease, or was
/// never leased, is never dropped, so a running build never loses its renewal to the cap
/// (until 12-21 the watcher leased only the first 32 records listed and starved the rest).
#[must_use]
pub fn over_cap(records: &[(String, Option<Value>)], cap: usize) -> Vec<String> {
    let excess = records.len().saturating_sub(cap);
    let mut idle: Vec<(u64, &str)> = records
        .iter()
        .filter_map(|(sid, state)| {
            let state = state.as_ref()?;
            (state["idle"] == true)
                .then(|| (state["idle_since"].as_u64().unwrap_or(0), sid.as_str()))
        })
        .collect();
    idle.sort_unstable();
    idle.into_iter()
        .take(excess)
        .map(|(_, sid)| sid.to_owned())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERY_30_OR_120: Config = Config {
        renew_seconds: 30,
        idle_renew_seconds: 120,
    };

    fn record() -> Value {
        json!({"session_id":"s","run_id":"r","tool_name":"build_work_finish","access_fingerprint":"f"})
    }

    #[test]
    fn the_shipped_file_parses() {
        // The file is live and may be changed on the server: only its shape and bounds count.
        let _ = Config::shipped();
    }

    #[test]
    fn values_outside_the_lease_bounds_are_refused() {
        let file = |renew: u64, idle: u64| {
            format!(r#"{{"schema_version":1,"renew_seconds":{renew},"idle_renew_seconds":{idle}}}"#)
        };
        assert_eq!(
            Config::parse(file(30, 120).as_bytes()).unwrap(),
            EVERY_30_OR_120
        );
        assert!(
            Config::parse(file(61, 120).as_bytes()).is_err(),
            "fewer than 3 leases per lease"
        );
        assert!(Config::parse(file(4, 120).as_bytes()).is_err());
        assert!(
            Config::parse(file(30, 121).as_bytes()).is_err(),
            "idle must stay inside 2/3 of a lease"
        );
        assert!(
            Config::parse(file(30, 20).as_bytes()).is_err(),
            "idle below renew"
        );
        assert!(Config::parse(
            br#"{"schema_version":1,"renew_seconds":30,"idle_renew_seconds":120,"x":1}"#
        )
        .is_err());
    }

    #[test]
    fn a_lease_is_due_first_then_by_activity_and_at_once_for_a_changed_record() {
        let record = record();
        assert!(due(None, &record, 0, &EVERY_30_OR_120));
        let active = sent(&record, 100, 1, None);
        assert!(!due(Some(&active), &record, 129, &EVERY_30_OR_120));
        assert!(due(Some(&active), &record, 130, &EVERY_30_OR_120));
        let idle = sent(&record, 100, 0, None);
        assert!(!due(Some(&idle), &record, 219, &EVERY_30_OR_120));
        assert!(due(Some(&idle), &record, 220, &EVERY_30_OR_120));
        let mut changed = record.clone();
        changed["registered_at"] = json!(150);
        assert!(
            due(Some(&idle), &changed, 151, &EVERY_30_OR_120),
            "a new build call renews at once"
        );
        assert!(
            due(
                Some(&json!({"record":record})),
                &record,
                101,
                &EVERY_30_OR_120
            ),
            "unreadable state"
        );
    }

    #[test]
    fn idle_since_is_kept_across_idle_leases_and_reset_by_a_job_or_a_new_record() {
        let record = record();
        let first = sent(&record, 100, 0, None);
        let second = sent(&record, 220, 0, Some(&first));
        assert_eq!(second["idle_since"], 100);
        assert_eq!(sent(&record, 340, 1, Some(&second))["idle"], false);
        let mut changed = record.clone();
        changed["registered_at"] = json!(300);
        assert_eq!(sent(&changed, 340, 0, Some(&second))["idle_since"], 340);
    }

    #[test]
    fn an_unconfirmed_revoke_is_tried_less_and_less_often_for_a_day() {
        let mut record = record();
        assert!(!withdrawn(&record));
        withdraw(&mut record, "revoked: build access refused", 1000);
        assert!(withdrawn(&record) && revoke_due(&record, 1000));
        let mut at = 1000;
        let mut waits = Vec::new();
        for _ in 0..6 {
            assert!(revoke_failed(&mut record, at));
            let next = record["revoke"]["next_at"].as_u64().unwrap();
            assert!(!revoke_due(&record, next - 1) && revoke_due(&record, next));
            waits.push(next - at);
            at = next;
        }
        assert_eq!(waits, vec![5, 10, 20, 40, 60, 60]);
        assert!(!revoke_failed(&mut record, 1000 + REVOKE_FOR_SECONDS));
    }

    #[test]
    fn the_cap_drops_only_the_longest_idle_records() {
        let idle = |since: u64| Some(json!({"idle":true,"idle_since":since,"at":since}));
        let active = Some(json!({"idle":false,"at":5}));
        let records = vec![
            ("a".to_owned(), idle(50)),
            ("b".to_owned(), active.clone()),
            ("c".to_owned(), idle(10)),
            ("d".to_owned(), None),
            ("e".to_owned(), idle(30)),
        ];
        assert_eq!(over_cap(&records, 5), Vec::<String>::new());
        assert_eq!(over_cap(&records, 3), vec!["c".to_owned(), "e".to_owned()]);
        // Never an active or never-leased record, even when that leaves more than the cap.
        assert_eq!(
            over_cap(&records, 0),
            vec!["c".to_owned(), "e".to_owned(), "a".to_owned()]
        );
    }

    #[test]
    fn a_job_longer_than_a_lease_never_lapses_whatever_the_activity_seen() {
        // Passes every 5 s for 10 minutes; a lease lasts LEASE_SECONDS from when it is sent.
        // Even if every reply said "nothing renewed" (idle), the gap stays inside one lease.
        for updated in [1, 0] {
            let record = record();
            let (mut state, mut lease_until) = (None, 0);
            for now in (0..600).step_by(5) {
                assert!(
                    now < lease_until || state.is_none(),
                    "lease lapsed at {now} (updated {updated})"
                );
                if due(state.as_ref(), &record, now, &EVERY_30_OR_120) {
                    state = Some(sent(&record, now, updated, state.as_ref()));
                    lease_until = now + LEASE_SECONDS;
                }
            }
        }
    }
}
