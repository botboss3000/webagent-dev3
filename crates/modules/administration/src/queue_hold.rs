//! The build queue held by an uncertain release, as the administrator alert watch sees it.
//!
//! While a release that ended uncertain holds every later release, the build broker's
//! dashboard feed (`v3_build_dashboard`) carries it as `queue_hold` (build-service/README.md
//! "Uncertain release check"). This module parses that block again as untrusted input and
//! decides the one administrator alert per hold. Report-only: nothing here changes the queue.
use serde_json::{json, Value};

/// Memory row key for the watch (see `webagent_notifications::alerts::memory`).
pub const MEMORY_KEY: &str = "broker_queue_held";
/// A hold younger than this is not alerted yet: the broker's own first board notes come after
/// its `uncertain_alert_minutes` (default 5), and most holds are settled by then.
pub const ALERT_AFTER_SECONDS: f64 = 300.0;
const MAX_TEXT: usize = 120;

/// The holding release as the alert names it.
#[derive(Clone, Debug, PartialEq)]
pub struct Hold {
    pub job_id: String,
    pub operation: String,
    pub task_id: Option<String>,
    pub session: Option<String>,
    /// When the release ended uncertain (seconds since the epoch), when recorded.
    pub finished_at: Option<f64>,
    /// Jobs queued behind it.
    pub waiting: u64,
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

fn label(value: &Value, max: usize) -> anyhow::Result<Option<String>> {
    match value {
        Value::Null => Ok(None),
        Value::String(text)
            if (1..=max).contains(&text.len())
                && text
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')) =>
        {
            Ok(Some(text.clone()))
        }
        _ => anyhow::bail!("Queue hold label out of bounds"),
    }
}

/// Parse the dashboard's `queue_hold` value; `None` when nothing holds the queue.
///
/// # Errors
/// A value that is neither null nor a hold with bounded fields.
pub fn parse(hold: &Value) -> anyhow::Result<Option<Hold>> {
    if hold.is_null() {
        return Ok(None);
    }
    if !hold.is_object() {
        anyhow::bail!("Queue hold must be an object");
    }
    let Some(job) = job_id(&hold["job_id"]) else {
        anyhow::bail!("Queue hold job_id must be a job id");
    };
    let operation = label(&hold["operation"], 40)?.unwrap_or_else(|| "release".to_owned());
    let task_id = label(&hold["task_id"], 80)?;
    // A chat title: any text, but bounded and without control characters.
    let session = match &hold["session"] {
        Value::Null => None,
        Value::String(text)
            if !text.is_empty() && text.len() <= 200 && !text.chars().any(char::is_control) =>
        {
            Some(text.chars().take(MAX_TEXT).collect())
        }
        _ => anyhow::bail!("Queue hold session out of bounds"),
    };
    let finished_at = match &hold["finished_at"] {
        Value::Null => None,
        value => Some(
            value
                .as_f64()
                .filter(|t| t.is_finite() && *t >= 0.0)
                .ok_or_else(|| anyhow::anyhow!("Queue hold finished_at out of bounds"))?,
        ),
    };
    let waiting = match &hold["waiting"] {
        Value::Null => 0,
        value => value
            .as_u64()
            .filter(|n| *n <= 100_000)
            .ok_or_else(|| anyhow::anyhow!("Queue hold waiting out of bounds"))?,
    };
    Ok(Some(Hold {
        job_id: job,
        operation,
        task_id,
        session,
        finished_at,
        waiting,
    }))
}

/// What the watch has already alerted on (one memory row): the holding release, if any.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub job_id: Option<String>,
}

impl Memory {
    /// The stored row; an unreadable row is empty memory (at worst one repeated alert).
    #[must_use]
    pub fn from_value(value: Option<&Value>) -> Self {
        Self {
            job_id: value.and_then(|v| job_id(&v["job_id"])),
        }
    }

    /// The row to store.
    #[must_use]
    pub fn to_value(&self) -> Value {
        json!({"job_id":self.job_id})
    }
}

/// The alert one watch pass raises (if any), and the memory to store afterwards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decision {
    /// Raise the held-queue alert with this one-line detail.
    pub alert: Option<String>,
    pub memory: Memory,
}

/// Decide the alert for the current hold given what was already alerted.
///
/// - A hold alerts once, after [`ALERT_AFTER_SECONDS`]; the same hold on later passes, or
///   after a restart, does not repeat it (the broker's board notes and the Builds page's
///   Steward incident carry the repeats).
/// - No hold forgets the alerted release, so a later hold alerts again.
#[must_use]
pub fn decide(hold: Option<&Hold>, memory: &Memory, now: f64) -> Decision {
    let Some(hold) = hold else {
        return Decision {
            alert: None,
            memory: Memory::default(),
        };
    };
    let young = hold
        .finished_at
        .is_some_and(|t| now - t < ALERT_AFTER_SECONDS);
    if memory.job_id.as_deref() == Some(hold.job_id.as_str()) || young {
        return Decision {
            alert: None,
            memory: memory.clone(),
        };
    }
    let mut detail = format!(
        "release {} ({}, task {}",
        &hold.job_id[..8],
        hold.operation,
        hold.task_id.as_deref().unwrap_or("unknown")
    );
    if let Some(session) = &hold.session {
        detail.push_str(&format!(", session \"{session}\""));
    }
    detail.push_str(&format!(
        "); {} {} waiting",
        hold.waiting,
        if hold.waiting == 1 { "build" } else { "builds" }
    ));
    Decision {
        alert: Some(detail),
        memory: Memory {
            job_id: Some(hold.job_id.clone()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const JOB: &str = "1d0c0a5e-0000-4000-8000-000000000001";

    fn hold(finished_at: f64) -> Value {
        json!({"job_id":JOB,"task_id":"docs-task","session":"Docs chat","operation":"plugin_deploy",
            "finished_at":finished_at,"reason":"checkout changed","hot":true,"waiting":3,"next":"reconcile",
            "serving":true})
    }

    #[test]
    fn no_hold_parses_to_none_and_forgets() {
        assert_eq!(parse(&Value::Null).unwrap(), None);
        let memory = Memory {
            job_id: Some(JOB.into()),
        };
        assert_eq!(
            decide(None, &memory, 1000.0),
            Decision {
                alert: None,
                memory: Memory::default()
            }
        );
    }

    #[test]
    fn a_hold_alerts_once_after_the_wait_naming_the_release() {
        let parsed = parse(&hold(1000.0)).unwrap().unwrap();
        let early = decide(
            Some(&parsed),
            &Memory::default(),
            1000.0 + ALERT_AFTER_SECONDS - 1.0,
        );
        assert_eq!(early.alert, None);
        assert_eq!(early.memory, Memory::default());
        let due = decide(
            Some(&parsed),
            &Memory::default(),
            1000.0 + ALERT_AFTER_SECONDS,
        );
        assert_eq!(
            due.alert.as_deref(),
            Some("release 1d0c0a5e (plugin_deploy, task docs-task, session \"Docs chat\"); 3 builds waiting")
        );
        assert_eq!(due.memory.job_id.as_deref(), Some(JOB));
        let again = decide(Some(&parsed), &due.memory, 99_999.0);
        assert_eq!(again.alert, None);
        // Restart: the stored row reads back as the same memory.
        assert_eq!(Memory::from_value(Some(&due.memory.to_value())), due.memory);
    }

    #[test]
    fn a_new_hold_alerts_again() {
        let parsed = parse(&hold(0.0)).unwrap().unwrap();
        let other = Memory {
            job_id: Some("2d0c0a5e-0000-4000-8000-000000000001".into()),
        };
        assert!(decide(Some(&parsed), &other, 10_000.0).alert.is_some());
    }

    #[test]
    fn untrusted_fields_out_of_bounds_refuse_the_report() {
        for (key, value) in [
            ("job_id", json!("not-a-job")),
            ("task_id", json!("has space")),
            ("operation", json!(7)),
            ("session", json!("line\nbreak")),
            ("finished_at", json!(-1)),
            ("waiting", json!(1_000_000)),
        ] {
            let mut value_hold = hold(0.0);
            value_hold[key] = value;
            assert!(parse(&value_hold).is_err(), "{key}");
        }
        assert!(parse(&json!([])).is_err());
        assert!(Memory::from_value(Some(&json!({"job_id":"x"})))
            .job_id
            .is_none());
    }

    #[test]
    fn missing_optional_fields_still_alert() {
        let parsed = parse(&json!({"job_id":JOB})).unwrap().unwrap();
        assert_eq!(
            decide(Some(&parsed), &Memory::default(), 0.0)
                .alert
                .as_deref(),
            Some("release 1d0c0a5e (release, task unknown); 0 builds waiting")
        );
    }
}
