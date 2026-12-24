//! Broker failures as the issue intake files them (brief 11, docs/issue-reporting.md "System failures").
//!
//! The build broker's dashboard feed (`v3_build_dashboard`) carries `broker_failures`: start-failure runs that ended
//! in a good start, and release jobs that failed on the broker's own side (build-service/README.md "Broker failures").
//! This module parses that block again as untrusted input and decides what to file, once per item. A broker without
//! the field gives nothing to file. Report-only: nothing here changes the broker.
use serde_json::{json, Value};

/// Memory row key for the watch (see `webagent_notifications::alerts::memory`).
pub const MEMORY_KEY: &str = "broker_failures_filed";
/// Seconds between reads; the watch also reads once soon after the app starts (so after each release).
pub const CHECK_SECONDS: u64 = 1800;
/// Failed reads in a row that make one "broker not answering" entry.
pub const UNANSWERED_LIMIT: u32 = 3;
const KEEP_FILED: usize = 64;
const MAX_ROWS: usize = 20;
const MAX_TEXT: usize = 160;

/// One run of failed starts, ended by a good start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Start {
    pub id: u64,
    pub count: u64,
    /// "<ExceptionType> at <file>:<line> (broker|supervisor)" and its count, most frequent first.
    pub kinds: Vec<(String, u64)>,
}

/// One release that failed on the broker's side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub job_id: String,
    pub operation: String,
    pub phase: String,
    pub kind: String,
    /// The broker task the job belongs to, when the row names it.
    pub task: Option<String>,
    /// Where the broker failed, `<ExceptionType> at <file>.py:<line>`, when it is known.
    pub reason: Option<String>,
}

/// The parsed block; rows that do not fit the bounds are dropped.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Failures {
    pub starts: Vec<Start>,
    pub releases: Vec<Release>,
}

fn text(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|t| {
            !t.is_empty()
                && t.len() <= MAX_TEXT
                && t.chars().all(|c| c.is_ascii() && !c.is_ascii_control())
        })
        .map(str::to_owned)
}

fn label(value: &Value) -> Option<String> {
    text(value).filter(|t| {
        t.len() <= 60
            && t.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    })
}

/// `<ExceptionType> at <file>.py:<line>` (build-service/README.md "Broker failures"); anything else
/// is dropped.
fn reason(value: &Value) -> Option<String> {
    let word = |t: &str, extra: &str| {
        (1..=60).contains(&t.len())
            && t.chars()
                .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
    };
    text(value).filter(|t| {
        let Some((kind, place)) = t.split_once(" at ") else {
            return false;
        };
        let Some((file, line)) = place.split_once(".py:") else {
            return false;
        };
        kind.starts_with(|c: char| c.is_ascii_uppercase())
            && word(kind, "_")
            && word(file, "_.-")
            && (1..=6).contains(&line.len())
            && line.bytes().all(|b| b.is_ascii_digit())
    })
}

fn job_id(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|v| {
            v.len() == 36
                && v.bytes()
                    .all(|b| (b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) || b == b'-')
        })
        .map(str::to_owned)
}

/// Parse the dashboard's `broker_failures` value (null or missing: nothing).
#[must_use]
pub fn parse(value: &Value) -> Failures {
    let rows = |key: &str| {
        value[key]
            .as_array()
            .map(|r| r.iter().take(MAX_ROWS).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let starts = rows("starts")
        .into_iter()
        .filter_map(|row| {
            let mut kinds: Vec<(String, u64)> = row["kinds"]
                .as_object()?
                .iter()
                .take(9)
                .filter_map(|(k, n)| Some((text(&json!(k))?, n.as_u64()?)))
                .collect();
            kinds.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            Some(Start {
                id: row["id"].as_u64()?,
                count: row["count"].as_u64().filter(|n| *n > 0)?,
                kinds,
            })
        })
        .collect();
    let releases = rows("releases")
        .into_iter()
        .filter_map(|row| {
            Some(Release {
                job_id: job_id(&row["job_id"])?,
                operation: label(&row["operation"])?,
                phase: label(&row["phase"]).unwrap_or_else(|| "unknown".to_owned()),
                kind: label(&row["kind"])?,
                task: text(&row["task"]).filter(|t| {
                    t.len() <= 80
                        && t.chars()
                            .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
                }),
                reason: reason(&row["reason"]),
            })
        })
        .collect();
    Failures { starts, releases }
}

/// What was already filed (one memory row): item ids, newest last, and the failed-read run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub filed: Vec<String>,
    pub unanswered: u32,
    pub unanswered_filed: bool,
    /// A read has answered once: from then on new items are filed (the backlog before it is only remembered).
    pub seeded: bool,
}

impl Memory {
    /// The stored row; an unreadable row is empty memory.
    #[must_use]
    pub fn from_value(value: Option<&Value>) -> Self {
        let Some(value) = value else {
            return Self::default();
        };
        Self {
            filed: value["filed"]
                .as_array()
                .map(|ids| ids.iter().filter_map(text).collect())
                .unwrap_or_default(),
            unanswered: value["unanswered"]
                .as_u64()
                .map_or(0, |n| u32::try_from(n).unwrap_or(u32::MAX)),
            unanswered_filed: value["unanswered_filed"].as_bool().unwrap_or(false),
            seeded: value["seeded"].as_bool().unwrap_or(false),
        }
    }

    /// The row to store.
    #[must_use]
    pub fn to_value(&self) -> Value {
        json!({"filed":self.filed,"unanswered":self.unanswered,"unanswered_filed":self.unanswered_filed,"seeded":self.seeded})
    }
}

/// One entry to file: place and cause make its key; `high` sets the priority.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub place: String,
    pub cause: String,
    pub high: bool,
    /// What this occurrence was (job, task, code line): kept with it, not part of the key.
    pub meta: Value,
}

/// The items not filed before, and the memory to store after filing them. A read that answered ends a failed-read run.
///
/// The first answered read (`seeded` unset): the backlog from before this intake is only remembered, not filed.
/// Items are keyed by cause, not job: repeats of one cause count as occurrences on one entry.
#[must_use]
pub fn decide(failures: &Failures, memory: &Memory) -> (Vec<Item>, Memory) {
    let first = !memory.seeded;
    let mut next = Memory {
        filed: memory.filed.clone(),
        unanswered: 0,
        unanswered_filed: false,
        seeded: true,
    };
    let mut items = Vec::new();
    for start in &failures.starts {
        let id = format!("start:{}", start.id);
        if next.filed.contains(&id) {
            continue;
        }
        let kinds: Vec<String> = start
            .kinds
            .iter()
            .map(|(kind, n)| format!("{kind} ({n})"))
            .collect();
        let first = start
            .kinds
            .first()
            .map_or("unknown cause", |(kind, _)| kind.as_str());
        items.push(Item {
            place: format!("broker start failed: {first}"),
            cause: format!(
                "{} failed starts before a good one; {}",
                start.count,
                kinds.join(", ")
            ),
            high: true,
            meta: json!({}),
        });
        next.filed.push(id);
    }
    for release in &failures.releases {
        let id = format!("release:{}", release.job_id);
        if next.filed.contains(&id) {
            continue;
        }
        items.push(Item {
            // The fault without its line, which every broker release moves. In the place: the
            // tracker masks a file name in a cause.
            place: match release.reason.as_deref().and_then(|r| r.rsplit_once(':')) {
                Some((fault, _line)) => format!(
                    "broker release failed: {} at {}: {fault}",
                    release.operation, release.phase
                ),
                None => format!(
                    "broker release failed: {} at {}",
                    release.operation, release.phase
                ),
            },
            cause: release.kind.clone(),
            high: false,
            meta: json!({"job_id":release.job_id,"task_id":release.task,"reason":release.reason}),
        });
        next.filed.push(id);
    }
    if first {
        items.clear();
    }
    let excess = next.filed.len().saturating_sub(KEEP_FILED);
    next.filed.drain(..excess);
    (items, next)
}

/// A read that did not answer: the third in a row files one high entry, once until a read answers again.
#[must_use]
pub fn unanswered(memory: &Memory) -> (Option<Item>, Memory) {
    let mut next = memory.clone();
    next.unanswered = next.unanswered.saturating_add(1);
    if next.unanswered >= UNANSWERED_LIMIT && !next.unanswered_filed {
        next.unanswered_filed = true;
        let item = Item {
            place: "broker not answering".to_owned(),
            cause: format!(
                "{UNANSWERED_LIMIT} reads in a row, {} minutes apart",
                CHECK_SECONDS / 60
            ),
            high: true,
            meta: json!({}),
        };
        return (Some(item), next);
    }
    (None, next)
}

#[cfg(test)]
mod tests {
    use super::*;

    const JOB: &str = "0d28dda7-0000-4000-8000-000000000001";

    fn feed() -> Value {
        json!({"starts":[{"id":100,"count":43,"first_at":100.0,"last_at":700.0,"recovered_at":710.0,
            "kinds":{"broker exited during startup without a traceback":40,"ModuleNotFoundError at host.py:12 (broker)":3}}],
            "releases":[{"job_id":JOB,"operation":"build_deploy","phase":"admission_failed","kind":"input-drift","finished_at":5.0},
                {"job_id":"not-a-job","operation":"build_deploy","phase":"x","kind":"contract"}]})
    }

    #[test]
    fn each_item_files_once_and_survives_a_restart() {
        let failures = parse(&feed());
        assert_eq!(failures.releases.len(), 1, "a malformed row is dropped");
        let seeded = Memory {
            seeded: true,
            ..Memory::default()
        };
        let (items, memory) = decide(&failures, &seeded);
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[0].place,
            "broker start failed: broker exited during startup without a traceback"
        );
        assert!(items[0]
            .cause
            .starts_with("43 failed starts before a good one;"));
        assert!(items[0].high);
        assert_eq!(
            items[1].place,
            "broker release failed: build_deploy at admission_failed"
        );
        assert!(!items[1].high);
        let restored = Memory::from_value(Some(&memory.to_value()));
        assert_eq!(restored, memory);
        assert!(decide(&failures, &restored).0.is_empty());
    }

    #[test]
    fn a_release_is_keyed_by_what_failed_and_keeps_its_job() {
        let row = |job: u8, reason: &str| {
            json!({"job_id":format!("0d28dda7-0000-4000-8000-00000000000{job}"),"task":"some-task",
                "operation":"build_deploy","phase":"failed","kind":"contract","reason":reason})
        };
        let failures = parse(&json!({"releases":[
            row(1, "AdmissionTimeout at resources.py:433"),
            row(2, "AdmissionTimeout at resources.py:440"),
            row(3, "KeyError at host.py:12"),
            row(4, "message with a secret at x"),
        ]}));
        let seeded = Memory {
            seeded: true,
            ..Memory::default()
        };
        let (items, _) = decide(&failures, &seeded);
        assert_eq!(
            items.iter().map(|i| i.place.as_str()).collect::<Vec<_>>(),
            [
                "broker release failed: build_deploy at failed: AdmissionTimeout at resources.py",
                "broker release failed: build_deploy at failed: AdmissionTimeout at resources.py",
                "broker release failed: build_deploy at failed: KeyError at host.py",
                "broker release failed: build_deploy at failed",
            ]
        );
        assert!(items.iter().all(|item| item.cause == "contract"));
        assert_eq!(
            items[1].meta,
            json!({"job_id":"0d28dda7-0000-4000-8000-000000000002","task_id":"some-task",
                "reason":"AdmissionTimeout at resources.py:440"})
        );
        assert!(items[3].meta["reason"].is_null());
    }

    #[test]
    fn the_first_read_remembers_the_backlog_without_filing_it() {
        let failures = parse(&feed());
        let (items, memory) = decide(&failures, &Memory::default());
        assert!(items.is_empty());
        assert_eq!(memory.filed.len(), 2);
        assert!(
            decide(&failures, &memory).0.is_empty(),
            "a restart with the same list files nothing"
        );
        // A read that never answered before the first answer does not count as seeding.
        let (_, down) = unanswered(&Memory::default());
        assert!(decide(&failures, &down).0.is_empty());
        assert_eq!(Memory::from_value(Some(&down.to_value())).unanswered, 1);
    }

    #[test]
    fn a_broker_without_the_field_files_nothing() {
        assert_eq!(parse(&Value::Null), Failures::default());
        assert_eq!(parse(&json!({"starts":"x"})), Failures::default());
        assert!(decide(&Failures::default(), &Memory::default())
            .0
            .is_empty());
    }

    #[test]
    fn three_unanswered_reads_are_one_high_entry() {
        let (first, memory) = unanswered(&Memory::default());
        let (second, memory) = unanswered(&memory);
        let (third, memory) = unanswered(&memory);
        assert!(first.is_none() && second.is_none());
        assert!(third.is_some_and(|item| item.high && item.place == "broker not answering"));
        assert!(
            unanswered(&memory).0.is_none(),
            "filed once while it stays down"
        );
        let (_, answered) = decide(&Failures::default(), &memory);
        assert_eq!((answered.unanswered, answered.unanswered_filed), (0, false));
    }

    #[test]
    fn rows_out_of_bounds_are_dropped_or_capped() {
        let long = "x".repeat(161);
        let rows: Vec<Value> = (0..30)
            .map(|n| {
                let mut row = json!({"id":n,"count":1,"kinds":{"A at a.py:1":1,"bad\u{7}":1}});
                row["kinds"][long.as_str()] = json!(2);
                row
            })
            .collect();
        let failures = parse(&json!({"starts":rows,"releases":[
            {"job_id":JOB,"operation":"build_deploy","phase":"bad phase!","kind":"contract"},
            {"job_id":JOB,"operation":"build_deploy","kind":"contract"}]}));
        assert_eq!(failures.starts.len(), 20);
        assert_eq!(
            failures.starts[0].kinds,
            vec![("A at a.py:1".to_owned(), 1)]
        );
        assert_eq!(failures.releases[0].phase, "unknown");
        assert!(parse(&json!({"starts":[{"id":1,"count":0,"kinds":{}}]}))
            .starts
            .is_empty());
    }

    #[test]
    fn the_filed_list_is_bounded() {
        let mut memory = Memory {
            seeded: true,
            ..Memory::default()
        };
        for n in 0..100 {
            let failures = Failures {
                starts: vec![Start {
                    id: n,
                    count: 1,
                    kinds: vec![],
                }],
                releases: vec![],
            };
            memory = decide(&failures, &memory).1;
        }
        assert_eq!(memory.filed.len(), KEEP_FILED);
        assert_eq!(memory.filed.last().map(String::as_str), Some("start:99"));
    }
}
