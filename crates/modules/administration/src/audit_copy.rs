//! The host's protected copy of account events, as the app sees it: when administrators are told
//! that it has a problem.
//!
//! A program of the host's root user copies account events every 15 minutes into files that the
//! app cannot change. It leaves a small status (`runtime/host/audit-copy.json`: times and fixed
//! words) in a folder that the app's containers can only read. Whoever controls the app can hide
//! the alert, but not change the status from there. The app's account on the host could put
//! another folder in its place, so only the program's own `status.json` in its state folder is
//! proof. An installation without the program has no status and gets no alert.
use serde::Deserialize;
use serde_json::{json, Value};

/// The status, below the runtime folder.
pub const STATUS: &str = "host/audit-copy.json";
/// Largest status accepted.
pub const MAX_BYTES: u64 = 4096;
/// Memory row key for the watch (see `webagent_notifications::alerts::memory`).
pub const MEMORY_KEY: &str = "audit_copy";
/// Four runs without a good one.
const STALE_SECONDS: u64 = 3600;
/// Good runs must be missing for this long under the watch's eyes: after the host was off or
/// asleep, the program needs its next run first (10 minutes after a start, then every 15).
const STALE_WAIT_SECONDS: u64 = 1200;
/// The watch looks every 5 minutes, the first time a minute after a start; after a longer pause
/// the host was off or asleep. The program runs 10 minutes after a start, so a second start could
/// give a false alarm only 15 minutes or more after the first, and then the looks lie at least
/// 10 minutes apart.
const PAUSE_SECONDS: u64 = 540;
/// A problem is over after this long without it.
const OVER_SECONDS: u64 = 3600;
/// A problem that lasts is told again after this long.
const REPEAT_SECONDS: u64 = 86_400;
/// How far the host's clock may be ahead.
const AHEAD_SECONDS: u64 = 300;

/// What the program says about a problem, and what administrators read.
const PROBLEMS: [(&str, &str); 5] = [
    ("app_db_unreadable", "app.db could not be read"),
    (
        "accounts_file_unreadable",
        "the accounts' file could not be read",
    ),
    (
        "accounts_file_not_named",
        "app.db no longer names the accounts' file that is in use",
    ),
    (
        "older_database",
        "an older database was put back, or events were removed",
    ),
    ("took_too_long", "reading took too long"),
];

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Problem {
    at: u64,
    problems: Vec<String>,
}

/// The program's status after its newest run.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Status {
    version: u32,
    ran_at: u64,
    last_good: Option<u64>,
    /// The newest run with a problem, also when later ones were good.
    last_problem: Option<Problem>,
}

/// Parse and check the program's status.
///
/// # Errors
/// An unknown field, version or word, or a time that lies ahead of `now`.
pub fn parse(text: &[u8], now: u64) -> anyhow::Result<Status> {
    let status: Status = serde_json::from_slice(text)?;
    let latest = now.saturating_add(AHEAD_SECONDS);
    let time = |at: u64| at <= latest;
    let problem = status.last_problem.as_ref();
    let known = |word: &String| PROBLEMS.iter().any(|(known, _)| known == word);
    anyhow::ensure!(
        status.version == 1
            && time(status.ran_at)
            && status.last_good.is_none_or(time)
            && problem.is_none_or(|problem| {
                time(problem.at)
                    && (1..=PROBLEMS.len()).contains(&problem.problems.len())
                    && problem.problems.iter().all(known)
            }),
        "Audit copy status refused"
    );
    Ok(status)
}

/// What the watch found in the status's place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// There is no file.
    Missing,
    /// It cannot be read, or its content was refused.
    Unreadable,
    Status(Status),
}

/// What administrators were already told (one memory row).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    /// A status was there once, so one that is gone is a problem.
    known: bool,
    /// The newest problem already looked at.
    seen: u64,
    /// The words of the problems that last or come and go; empty once they are over.
    words: Vec<String>,
    /// When they were last told.
    told: u64,
    /// When the watch first found good runs missing, without a pause since; 0 while they are not.
    stale_since: u64,
    /// The newest pass that found good runs missing; 0 while they are not.
    stale_seen: u64,
    /// When it was told that good runs are missing; 0 while they are not.
    stale_told: u64,
}

impl Memory {
    /// The stored row; an unreadable row is empty memory (at worst one repeated alert).
    #[must_use]
    pub fn from_value(value: Option<&Value>) -> Self {
        let Some(value) = value else {
            return Self::default();
        };
        let number = |name: &str| value[name].as_u64().unwrap_or(0);
        let words = value["words"].as_array().into_iter().flatten();
        Self {
            known: value["known"] == true,
            seen: number("seen"),
            words: words
                .filter_map(|word| word.as_str().map(str::to_owned))
                .collect(),
            told: number("told"),
            stale_since: number("stale_since"),
            stale_seen: number("stale_seen"),
            stale_told: number("stale_told"),
        }
    }
    /// The row to store.
    #[must_use]
    pub fn to_value(&self) -> Value {
        json!({"known":self.known,"seen":self.seen,"words":self.words,"told":self.told,
            "stale_since":self.stale_since,"stale_seen":self.stale_seen,"stale_told":self.stale_told})
    }
}

/// The alerts of one watch pass, each a kind and its detail, and the memory to store afterwards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    pub alerts: Vec<(&'static str, String)>,
    pub memory: Memory,
}

/// Decide the alerts for `found` given what was already told.
///
/// - A run with a problem alerts once, also when the next one is good again; a problem that
///   lasts, or comes and goes, is told again once a day until it is over.
/// - An hour without a good run alerts once and then once a day, but only when the watch has
///   found it for longer than the program needs until its next run. A pause of the watch
///   starts that time again: the host may have been off twice before the program ran.
/// - A status that was never there is an installation without the program: nothing.
#[must_use]
pub fn decide(found: &Found, memory: &Memory, now: u64) -> Decision {
    let mut memory = memory.clone();
    let mut alerts = Vec::new();
    let stale = match found {
        Found::Missing if !memory.known => return Decision { alerts, memory },
        Found::Missing => Some("its status is gone"),
        Found::Unreadable => Some("its status cannot be read"),
        Found::Status(status) => {
            let good = status.last_good.unwrap_or(0);
            if let Some(problem) = &status.last_problem {
                let news = problem
                    .problems
                    .iter()
                    .any(|word| !memory.words.contains(word));
                if problem.at > memory.seen
                    && (news || now.saturating_sub(memory.told) >= REPEAT_SECONDS)
                {
                    let said: Vec<&str> = PROBLEMS
                        .iter()
                        .filter(|(word, _)| problem.problems.iter().any(|found| found == word))
                        .map(|(_, said)| *said)
                        .collect();
                    alerts.push(("audit_copy_failed", said.join("; ")));
                    for word in &problem.problems {
                        if !memory.words.contains(word) {
                            memory.words.push(word.clone());
                        }
                    }
                    memory.told = now;
                }
                memory.seen = memory.seen.max(problem.at);
                if good.saturating_sub(problem.at) >= OVER_SECONDS {
                    memory.words.clear();
                }
            }
            (now.saturating_sub(good) > STALE_SECONDS)
                .then_some("no good run for more than an hour")
        }
    };
    memory.known = true;
    let Some(said) = stale else {
        memory.stale_since = 0;
        memory.stale_seen = 0;
        memory.stale_told = 0;
        return Decision { alerts, memory };
    };
    if memory.stale_since == 0 || now.saturating_sub(memory.stale_seen) > PAUSE_SECONDS {
        memory.stale_since = now;
    }
    memory.stale_seen = now;
    if now.saturating_sub(memory.stale_since) >= STALE_WAIT_SECONDS
        && now.saturating_sub(memory.stale_told) >= REPEAT_SECONDS
    {
        alerts.push(("audit_copy_stale", said.to_owned()));
        memory.stale_told = now;
    }
    Decision { alerts, memory }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn status(good: Option<u64>, problem: Option<(u64, &str)>, now: u64) -> Found {
        let problem = problem.map(|(at, word)| json!({"at":at,"problems":[word]}));
        let text =
            json!({"version":1,"ran_at":now,"last_good":good,"last_problem":problem}).to_string();
        Found::Status(parse(text.as_bytes(), now).unwrap())
    }
    /// The kinds of the alerts, and the memory as a restart finds it.
    fn pass(found: &Found, memory: &Memory, now: u64) -> (Vec<&'static str>, Memory) {
        let decision = decide(found, memory, now);
        let stored = decision.memory.to_value();
        assert_eq!(Memory::from_value(Some(&stored)), decision.memory);
        let kinds = decision.alerts.iter().map(|(kind, _)| *kind).collect();
        (kinds, decision.memory)
    }

    /// Passes every 5 minutes after `from`, up to `to`: how many alerts, and the memory.
    fn watched(found: &Found, memory: &Memory, from: u64, to: u64) -> (usize, Memory) {
        let mut memory = memory.clone();
        let mut told = 0;
        for now in (from + 300..=to).step_by(300) {
            let (kinds, next) = pass(found, &memory, now);
            assert!(kinds.iter().all(|kind| *kind == "audit_copy_stale"));
            told += kinds.len();
            memory = next;
        }
        (told, memory)
    }

    #[test]
    fn an_installation_without_the_program_is_not_told_anything() {
        let (kinds, memory) = pass(&Found::Missing, &Memory::default(), NOW);
        assert!(kinds.is_empty());
        assert_eq!(memory, Memory::default());
    }

    #[test]
    fn a_problem_is_told_once_and_again_after_a_day() {
        let word = "accounts_file_unreadable";
        let good = NOW - 60;
        let (kinds, memory) = pass(
            &status(Some(good), Some((NOW, word)), NOW),
            &Memory::default(),
            NOW,
        );
        assert_eq!(kinds, ["audit_copy_failed"]);
        let later = NOW + 900;
        let (kinds, memory) = pass(
            &status(Some(good), Some((later, word)), later),
            &memory,
            later,
        );
        assert!(kinds.is_empty());
        // Another problem is news at once.
        let next = later + 900;
        let other = status(Some(good), Some((next, "app_db_unreadable")), next);
        assert_eq!(pass(&other, &memory, next).0, ["audit_copy_failed"]);
        // It lasts for a day: told again.
        let day = NOW + REPEAT_SECONDS;
        let found = status(Some(day - 60), Some((day, word)), day);
        assert_eq!(pass(&found, &memory, day).0, ["audit_copy_failed"]);
    }

    #[test]
    fn a_problem_that_comes_and_goes_is_told_once_a_day_until_it_is_over() {
        let words = ["took_too_long", "app_db_unreadable"];
        let mut memory = Memory::default();
        let mut told = 0;
        // Every other run is good, and the bad ones take turns.
        for (run, word) in (0..90).zip(words.into_iter().cycle()) {
            let now = NOW + run * 1800;
            let bad = status(Some(now - 900), Some((now, word)), now);
            let (kinds, next) = pass(&bad, &memory, now);
            told += kinds.len();
            let good = status(Some(now + 900), Some((now, word)), now + 900);
            let (kinds, next) = pass(&good, &next, now + 900);
            assert!(kinds.is_empty());
            memory = next;
        }
        assert_eq!(told, 3, "one for each problem, and one a day later");
        // An hour without it: over, so the next time is news.
        let last = NOW + 89 * 1800;
        let over = last + OVER_SECONDS;
        let (_, memory) = pass(
            &status(Some(over), Some((last, words[1])), over),
            &memory,
            over,
        );
        let again = over + 900;
        let found = status(Some(over), Some((again, words[1])), again);
        assert_eq!(pass(&found, &memory, again).0, ["audit_copy_failed"]);
    }

    #[test]
    fn a_problem_of_one_run_is_told_although_the_next_was_good() {
        let found = status(Some(NOW), Some((NOW - 900, "older_database")), NOW);
        let (kinds, memory) = pass(&found, &Memory::default(), NOW);
        assert_eq!(kinds, ["audit_copy_failed"]);
        assert!(pass(&found, &memory, NOW + 60).0.is_empty());
    }

    #[test]
    fn missing_good_runs_are_told_once_a_day_until_one_is_good() {
        let known = pass(&status(Some(NOW), None, NOW), &Memory::default(), NOW).1;
        let late = NOW + STALE_SECONDS + 1;
        for found in [
            status(Some(NOW), None, late),
            Found::Missing,
            Found::Unreadable,
        ] {
            // Not at first sight: the host may just have woken up.
            let (kinds, memory) = pass(&found, &known, late);
            assert!(kinds.is_empty(), "{found:?}");
            let woke = late + STALE_WAIT_SECONDS - 60;
            let (kinds, after) = pass(&status(Some(woke), None, woke), &memory, woke);
            assert!(kinds.is_empty());
            assert_eq!(after, known);

            let told = late + STALE_WAIT_SECONDS;
            let (count, memory) = watched(&found, &memory, late, told - 300);
            assert_eq!(count, 0, "{found:?}");
            let (count, memory) = watched(&found, &memory, told - 300, told);
            assert_eq!(count, 1, "{found:?}");
            let day = told + REPEAT_SECONDS;
            let (count, memory) = watched(&found, &memory, told, day - 300);
            assert_eq!(count, 0, "{found:?}");
            let (count, memory) = watched(&found, &memory, day - 300, day);
            assert_eq!(count, 1, "{found:?}");
            let well = day + 600;
            let (kinds, memory) = pass(&status(Some(well), None, well), &memory, well);
            assert!(kinds.is_empty());
            assert_eq!(memory, known);
        }
    }

    /// The host is on for ten minutes, off again before the program ran, and on once more.
    #[test]
    fn a_host_that_was_off_twice_is_no_missing_run() {
        let known = pass(&status(Some(NOW), None, NOW), &Memory::default(), NOW).1;
        let first = NOW + 8 * 3600;
        let found = status(Some(NOW), None, first);
        let (count, memory) = watched(&found, &known, first, first + 600);
        assert_eq!(count, 0);
        let second = first + 8 * 3600;
        let (count, memory) = watched(&found, &memory, second, second + 900);
        assert_eq!(count, 0);
        // Still no run after the wait: told.
        let (count, _) = watched(&found, &memory, second + 900, second + 1500);
        assert_eq!(count, 1);
    }

    /// Off for eight minutes only, just before the program's first run. The watch looks one
    /// minute after a start and then every five.
    #[test]
    fn a_short_second_time_off_is_no_missing_run_either() {
        let known = pass(&status(Some(NOW), None, NOW), &Memory::default(), NOW).1;
        let start = NOW + 8 * 3600;
        let found = status(Some(NOW), None, start);
        let mut memory = known;
        for minute in [1, 6, 18, 23] {
            let (kinds, next) = pass(&found, &memory, start + minute * 60);
            assert!(kinds.is_empty(), "minute {minute}");
            memory = next;
        }
        // The program's run was due by now. Without one the copy is really too old: told.
        let (count, _) = watched(&found, &memory, start + 23 * 60, start + 38 * 60);
        assert_eq!(count, 1);
    }

    /// Looks that take a little longer than five minutes still count as one wait.
    #[test]
    fn a_copy_that_is_too_old_is_told_although_the_looks_are_late() {
        let known = pass(&status(Some(NOW), None, NOW), &Memory::default(), NOW).1;
        let late = NOW + STALE_SECONDS + 1;
        let found = status(Some(NOW), None, late);
        let mut memory = known;
        let mut told = 0;
        for look in 0..4 {
            let (kinds, next) = pass(&found, &memory, late + look * 420);
            told += kinds.len();
            memory = next;
        }
        assert_eq!(told, 1);
    }

    #[test]
    fn anything_but_the_agreed_status_is_refused() {
        let good = json!({"version":1,"ran_at":NOW,"last_good":NOW,"last_problem":null});
        assert!(parse(good.to_string().as_bytes(), NOW).is_ok());
        for (field, value) in [
            ("version", json!(2)),
            ("ran_at", json!(NOW + 86_400)),
            ("ran_at", json!("now")),
            ("last_good", json!(NOW + 86_400)),
            ("last_problem", json!({"at":NOW,"problems":[]})),
            ("last_problem", json!({"at":NOW,"problems":["<b>text</b>"]})),
            ("more", json!(1)),
        ] {
            let mut other = good.clone();
            other[field] = value;
            assert!(parse(other.to_string().as_bytes(), NOW).is_err(), "{other}");
        }
        assert!(parse(b"", NOW).is_err());
    }
}
