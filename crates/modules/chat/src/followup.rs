//! Durable follow-up queue records, validation, projection and user-plane SQL helpers.
use crate::{session::require_active_session, shared::require_chat_in, RecordCodec};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};

pub fn empty(sid: &str) -> Value {
    json!({"schema_version":1,"session_id":sid,"revision":0,"held":false,"reason":null,"entries":[]})
}

/// Whether queue entry `e` carries the person's answer to a stored request of an outside
/// agent's run (`request_rows`).
pub fn answers_outside(e: &Value) -> bool {
    e["request_rows"]
        .as_array()
        .is_some_and(|rows| !rows.is_empty())
}
/// Whether queue entry `e` waits to join work: the running run at its next step, or the next
/// run. One marked `own_run` (a message that an outside agent's work sent) joins no run: it
/// starts its own, so its words never become part of what the person asked for.
pub fn joins(e: &Value) -> bool {
    ready(e) && e["own_run"] != true
}

/// Whether queue entry `e` may be delivered.
pub fn ready(e: &Value) -> bool {
    e["status"] == "pending" && e["review_status"] == "acceptable" && e["choice"] == "steer"
}

/// The entries the next run is made of, in this order: the answers an outside agent waits for,
/// alone; what joins a run, together; one message that starts its own run.
pub fn next_run(entries: &[Value]) -> Vec<Value> {
    let pick = |test: fn(&Value) -> bool| -> Vec<Value> {
        entries.iter().filter(|e| test(e)).cloned().collect()
    };
    let answers = pick(|e| ready(e) && answers_outside(e));
    if !answers.is_empty() {
        return answers;
    }
    let together = pick(joins);
    if !together.is_empty() {
        return together;
    }
    pick(ready).into_iter().take(1).collect()
}

/// Whether the person wrote entry `e` themself, here in the app.
pub fn typed(e: &Value) -> bool {
    e["platform_notice"].is_null() && !e["agent_message"].is_object() && !through_outside(e)
}

/// Whether entry `e` is a form's answer that came through an outside agent.
pub fn through_outside(e: &Value) -> bool {
    !e["template"]["answered_through"].is_null()
}

/// The mark of the run that `picked` starts (`run.outside`) when no stored request names one: of
/// the notice or message that carries one. Null when the person wrote one of them: the run is
/// theirs.
pub fn outside_mark(picked: &[Value]) -> Value {
    if picked.iter().any(typed) {
        return Value::Null;
    }
    let marks = picked.iter().map(|e| &e["template"]["outside"]);
    marks
        .filter(|mark| mark.is_object())
        .last()
        .cloned()
        .unwrap_or_default()
}

pub fn public_entry(e: &Value) -> Value {
    let review = &e["review"];
    // The owner's own words for a refused message; empty shows the app's.
    let notice = (e["review_status"] == "unacceptable")
        .then(|| review["settings"]["rejection"].as_str())
        .flatten()
        .map(str::trim)
        .filter(|text| !text.is_empty());
    json!({
        "id": e["id"],
        "message_id": e["message_id"],
        "revision": e["revision"],
        "choice": e["choice"],
        "status": e["status"],
        "send_now": e["send_now"] == true,
        // Sent while a compaction-only run (`/compact`) works; delivered when it ends.
        "waiting_for_compaction": e["wait"] == "compaction",
        "content": e["content"],
        "attachments": e["attachments"],
        "consuming_run_id": e["consuming_run_id"],
        "batch_id": e["batch_id"],
        "review_status": e["review_status"],
        "review_notice": notice
    })
}

pub fn public(q: &Value) -> Value {
    json!({
        "queue": q["entries"].as_array().into_iter().flatten().map(public_entry).collect::<Vec<_>>(),
        "queue_state": {"held": q["held"], "reason": q["reason"], "revision": q["revision"]}
    })
}

pub fn validate_queue(s: &str, q: &Value) -> Result<()> {
    if q["schema_version"] != 1
        || q["session_id"] != s
        || q["revision"].as_u64().is_none()
        || q["held"].as_bool().is_none()
        || q["entries"].as_array().is_none_or(|entries| {
            entries.iter().any(|e| {
                e["id"].as_str().is_none()
                    || e["revision"].as_u64().is_none()
                    || e["content"].as_str().is_none()
                    || e["context_content"].as_str().is_none()
                    || e["attachments"].as_array().is_none()
                    || !matches!(e["choice"].as_str(), Some("steer" | "cancel"))
                    || !matches!(
                        e["status"].as_str(),
                        Some(
                            "pending"
                                | "reviewing"
                                | "held"
                                | "delivered"
                                | "cancelled"
                                | "rejected"
                        )
                    )
            })
        })
    {
        return Err(anyhow!(
            "Invalid or unsupported followup queue record for session {s}"
        ));
    }
    Ok(())
}

/// Records stored before steer-only delivery may still hold the retired `queue` and
/// `interrupt` choices; both now deliver as a steer.
pub fn retire_legacy_choices(q: &mut Value) {
    for e in q["entries"].as_array_mut().into_iter().flatten() {
        if matches!(e["choice"].as_str(), Some("queue" | "interrupt")) {
            e["choice"] = json!("steer");
        }
    }
}

pub async fn legacy_followup_fence<C: RecordCodec>(
    codec: &C,
    owner_user_id: &str,
    t: &mut Transaction<'_, Sqlite>,
    sid: &str,
    template: &Value,
) -> Result<()> {
    if template["requester_user_id"]
        .as_str()
        .is_some_and(|actor| actor != owner_user_id)
    {
        return Err(anyhow!("Private followup requester mismatch"));
    }
    if template["session_id"]
        .as_str()
        .is_some_and(|session| session != sid)
    {
        return Err(anyhow!("Private followup session mismatch"));
    }
    require_chat_in(codec, t, &json!({"session_id":sid})).await
}

pub fn legacy_message_meta_doc(
    owner_user_id: &str,
    entry: &Value,
    eligible: bool,
) -> Result<(String, Value)> {
    let id = entry["id"]
        .as_str()
        .ok_or_else(|| anyhow!("Followup id missing"))?;
    let mut meta =
        json!({"author_id":owner_user_id,"context_eligible":eligible,"queued":!eligible});
    if entry["agent_message"].is_object() {
        meta["agent_message"] = entry["agent_message"].clone();
        meta["message_kind"] = json!("agent_message");
        meta["author_name"] = json!(crate::messaging::author_name(&entry["agent_message"]));
    }
    if let Some(label) = entry["platform_notice"]["label"].as_str() {
        meta["message_kind"] = json!("agent_message");
        meta["author_name"] = json!(label);
        meta["platform_notice"] = entry["platform_notice"].clone();
    }
    if entry["review"]["not_reviewed"] == true {
        meta["not_reviewed"] = json!(true);
    } else if entry["review"]["status"] == "acceptable" {
        meta["reviewed"] = json!(true);
    }
    if eligible {
        meta["context_content"] = entry["context_content"].clone();
    }
    Ok((format!("message_meta:{id}"), meta))
}
/// What stands before and after a message that joins a running run, so that the model answers it
/// instead of reading it as part of the work.
pub const JOINED_BEFORE: &str = "[The user sent this message while you were working:]\n";
pub const JOINED_AFTER: &str = "\n[Answer or acknowledge it in your next reply, then continue the \
                                task if it still applies.]";
/// Key prefix of a session's follow-up ledger (`followup_queue:<session id>`).
pub const LEDGER_PREFIX: &str = "followup_queue:";
/// The first key after every [`LEDGER_PREFIX`] key (`;` follows `:`).
pub const LEDGER_END: &str = "followup_queue;";

pub async fn queue_read_tx<C: RecordCodec>(
    codec: &C,
    t: &mut Transaction<'_, Sqlite>,
    s: &str,
) -> Result<Value> {
    let r: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
        .bind(format!("{LEDGER_PREFIX}{s}"))
        .fetch_optional(&mut **t)
        .await?;
    let mut q = r
        .map(|v| codec.unseal(&v))
        .transpose()?
        .unwrap_or_else(|| empty(s));
    retire_legacy_choices(&mut q);
    validate_queue(s, &q)?;
    Ok(q)
}

/// Finished entries (delivered, cancelled or rejected) a queue keeps, newest last (C6); older
/// ones are dropped when the queue is written. Open entries are always kept. Their run slots are
/// released by the slot reconcile, which also releases a slot whose entry is gone.
pub const FINISHED_KEPT: usize = 32;

/// Drops all but the newest [`FINISHED_KEPT`] finished entries, keeping the order.
pub fn prune_finished(q: &mut Value) {
    let Some(entries) = q["entries"].as_array_mut() else {
        return;
    };
    let finished = |entry: &Value| {
        matches!(
            entry["status"].as_str(),
            Some("delivered" | "cancelled" | "rejected")
        )
    };
    let mut excess = entries
        .iter()
        .filter(|entry| finished(entry))
        .count()
        .saturating_sub(FINISHED_KEPT);
    entries.retain(|entry| {
        if excess > 0 && finished(entry) {
            excess -= 1;
            false
        } else {
            true
        }
    });
}

pub async fn queue_write_tx<C: RecordCodec>(
    codec: &C,
    t: &mut Transaction<'_, Sqlite>,
    q: &mut Value,
) -> Result<()> {
    q["revision"] = json!(q["revision"].as_u64().unwrap_or(0) + 1);
    prune_finished(q);
    let s = q["session_id"].as_str().unwrap();
    sqlx::query(
        "INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
    )
    .bind(format!("{LEDGER_PREFIX}{s}"))
    .bind(codec.seal(q)?)
    .execute(&mut **t)
    .await?;
    sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES(?,'queue_updated',?)")
        .bind(s)
        .bind(codec.encode_user_record(&json!({"revision":q["revision"]}))?)
        .execute(&mut **t)
        .await?;
    Ok(())
}

pub async fn queue_reserve<C: RecordCodec>(
    codec: &C,
    t: &mut Transaction<'_, Sqlite>,
    s: &str,
) -> Result<()> {
    sqlx::query("UPDATE docs SET key=key WHERE key=?")
        .bind(format!("session:{s}"))
        .execute(&mut **t)
        .await?;
    let present: i64 = sqlx::query_scalar("SELECT count(*) FROM docs WHERE key=?")
        .bind(format!("session:{s}"))
        .fetch_one(&mut **t)
        .await?;
    if present == 0 {
        return Err(anyhow!("Session not found"));
    }
    require_active_session(codec, t, s).await
}

#[cfg(test)]
mod pruning_tests {
    use serde_json::{json, Value};

    #[test]
    fn a_refused_entry_shows_only_the_owners_words_from_its_review() {
        let mut e = json!({"id":"f1","status":"rejected","review_status":"unacceptable","review":
            {"settings":{"criteria":"private","rejection":" Ask us about clothes. "}}});
        let view = super::public_entry(&e);
        assert_eq!(view["review_notice"], "Ask us about clothes.");
        assert!(!view.to_string().contains("private"));
        e["review_status"] = json!("review_error");
        assert!(super::public_entry(&e)["review_notice"].is_null());
        e["review"]["not_reviewed"] = json!(true);
        let (_, meta) = super::legacy_message_meta_doc("owner", &e, true).unwrap();
        assert_eq!(meta["not_reviewed"], true);
    }

    #[test]
    fn a_queue_keeps_its_open_entries_and_only_the_newest_finished_ones() {
        let mut entries: Vec<Value> = (0..40)
            .map(|n| json!({"id":format!("f{n}"),"status":"delivered"}))
            .collect();
        entries.insert(3, json!({"id":"open","status":"pending"}));
        let mut q = json!({"session_id":"s","entries":entries});
        super::prune_finished(&mut q);
        let ids: Vec<&str> = q["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["id"].as_str().unwrap())
            .collect();
        assert_eq!(ids.len(), super::FINISHED_KEPT + 1);
        assert_eq!(ids[0], "open");
        assert_eq!(ids[1], "f8");
        assert_eq!(*ids.last().unwrap(), "f39");
    }
}

/// An unheld ledger whose entries are all finished (ledgers keep delivered, cancelled
/// and rejected entries) has nothing to review, release or deliver. Skipping it saves
/// rereading its session every pass; a hold it would get (a failed last run, shutoff)
/// is applied on the first pass after a live entry arrives, before anything dispatches.
pub fn idle_ledger(q: &Value) -> bool {
    q["held"] != true
        && q["entries"].as_array().into_iter().flatten().all(|e| {
            matches!(
                e["status"].as_str(),
                Some("delivered" | "cancelled" | "rejected")
            )
        })
}
