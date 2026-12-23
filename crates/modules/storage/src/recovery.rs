//! Split recovery input: a run document's `input` items are sealed row by row in
//! `recovery_input`, committed with sealed metadata in the caller's transaction.
use crate::ScopedCodec;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqliteConnection};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

// LONG-CHATS stage 0 (docs/roadmap/long-runs-incremental.md): what the run-input save and read
// cost in this process, counters only. One relaxed add each; shown by `pool::counters()`.
static SAVES_FIRST: AtomicU64 = AtomicU64::new(0);
static SAVES_PROVEN: AtomicU64 = AtomicU64::new(0);
static SAVES_UNPROVEN: AtomicU64 = AtomicU64::new(0);
static SAVE_ROWS_US: AtomicU64 = AtomicU64::new(0);
static ROWS_APPENDED: AtomicU64 = AtomicU64::new(0);
static ROWS_REPLACED: AtomicU64 = AtomicU64::new(0);
static SAVES_WITH_EDITS: AtomicU64 = AtomicU64::new(0);
static ROWS_DELETED: AtomicU64 = AtomicU64::new(0);
static MANIFEST_ITEMS_MAX: AtomicU64 = AtomicU64::new(0);
static FULL_READS: AtomicU64 = AtomicU64::new(0);
static FULL_READ_ROWS: AtomicU64 = AtomicU64::new(0);
static FULL_READ_US: AtomicU64 = AtomicU64::new(0);

fn micros(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_micros()).unwrap_or(u64::MAX)
}

/// This process's run-input counters: saves with no stored reference (`saves_first`), with
/// rows proven by a kept copy (`saves_proven`) or read again (`saves_unproven`); time in the
/// row save (`save_rows_us`); rows written past the stored ones (`rows_appended`) and over
/// stored ones (`rows_replaced`, an edit inside the history such as compaction or dedup), the
/// saves with such an edit (`saves_with_edits`) and rows cut off (`rows_deleted`); the longest
/// hash list written (`manifest_items_max`); and full reads with their rows and time.
pub fn run_input_counters() -> Value {
    let load = |counter: &AtomicU64| counter.load(Ordering::Relaxed);
    json!({
        "saves_first": load(&SAVES_FIRST),
        "saves_proven": load(&SAVES_PROVEN),
        "saves_unproven": load(&SAVES_UNPROVEN),
        "save_rows_us": load(&SAVE_ROWS_US),
        "rows_appended": load(&ROWS_APPENDED),
        "rows_replaced": load(&ROWS_REPLACED),
        "saves_with_edits": load(&SAVES_WITH_EDITS),
        "rows_deleted": load(&ROWS_DELETED),
        "manifest_items_max": load(&MANIFEST_ITEMS_MAX),
        "full_reads": load(&FULL_READS),
        "full_read_rows": load(&FULL_READ_ROWS),
        "full_read_us": load(&FULL_READ_US),
    })
}

// RECOVERY-MANIFEST: hashes are committed inside AEAD-sealed metadata, never
// trusted from a caller or an unencrypted side table. Pair content and ciphertext
// digests to compare current input without decrypting unchanged retained rows.
pub fn recovery_digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// What a finished run keeps on disk: its input copy is emptied and its duplicate-result
/// tracking dropped, since later runs rebuild input from history and the session keeps the
/// tracking. A digest of the dropped input stays, so a later save still proves it holds the
/// same input. Runs that are not finished are returned unchanged. The engine keeps an
/// identical copy (`webagent_engine::repository::finished_record`), checked by a root test.
pub fn finished_run(run: &Value) -> Value {
    let mut record = run.clone();
    if matches!(
        record["status"].as_str(),
        Some("completed" | "cancelled" | "failed")
    ) {
        let emptied = record["input"].as_array().is_some_and(Vec::is_empty);
        if !(emptied && record["input_digest"].is_string()) {
            record["input_digest"] = json!(webagent_configuration::digest(&record["input"]));
        }
        record["input"] = json!([]);
        if let Some(fields) = record.as_object_mut() {
            fields.remove("tool_result_projection");
        }
    }
    record
}

// RECOVERY-HASH-STREAM: serde writes canonical compact JSON directly into the
// digest. No history-sized temporary JSON buffer is allocated for comparison.
// The digest must match recovery_digest(serde_json::to_vec(item)) exactly.
pub fn recovery_item_digest(item: &Value) -> Result<String> {
    struct HashWriter(Sha256);
    impl std::io::Write for HashWriter {
        /// Stream canonical JSON bytes into the recovery digest without retaining a history-sized buffer.
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }
        /// Finish the Write contract; this digest writer has no buffered bytes to flush.
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut writer = HashWriter(Sha256::new());
    serde_json::to_writer(&mut writer, item)?;
    Ok(format!("{:x}", writer.0.finalize()))
}

/// Optional extension of the v1 split format. Old records validate by decryption;
/// malformed manifests fail closed instead of silently falling back to that path.
pub fn recovery_manifest(reference: &Value, count: usize) -> Result<Option<Vec<(String, String)>>> {
    match reference.get("manifest") {
        None => Ok(None),
        Some(value) => {
            let pairs: Vec<(String, String)> = serde_json::from_value(value.clone())
                .map_err(|_| anyhow!("Invalid recovery input manifest"))?;
            if pairs.len() != count
                || pairs.iter().any(|(plain, sealed)| {
                    [plain, sealed].iter().any(|hash| {
                        hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                })
            {
                return Err(anyhow!("Invalid recovery input manifest"));
            }
            Ok(Some(pairs))
        }
    }
}

/// Reconstruct a split recovery record under the reader's transaction.
/// Legacy records contain input inline and need no migration on read. Missing
/// rows or gaps are corruption, never an excuse to resume with partial input.
pub async fn read_document<C: ScopedCodec>(
    connection: &mut SqliteConnection,
    codec: &C,
    raw: &[u8],
) -> Result<Value> {
    let mut value = codec.unseal(raw)?;
    if let Some(reference) = value.get("_recovery_input").cloned() {
        if reference["version"] != 1 {
            return Err(anyhow!("Unsupported recovery input version"));
        }
        let started = Instant::now();
        let rid = value["id"]
            .as_str()
            .ok_or_else(|| anyhow!("Recovery record has no run id"))?;
        let count = reference["count"]
            .as_u64()
            .ok_or_else(|| anyhow!("Invalid recovery input count"))?;
        let rows =
            sqlx::query("SELECT ordinal,item FROM recovery_input WHERE run_id=? ORDER BY ordinal")
                .bind(rid)
                .fetch_all(&mut *connection)
                .await?;
        if rows.len() as u64 != count {
            return Err(anyhow!("Incomplete recovery input"));
        }
        let manifest = recovery_manifest(&reference, rows.len())?;
        let mut input = Vec::with_capacity(rows.len());
        for (ordinal, row) in rows.iter().enumerate() {
            if row.get::<i64, _>("ordinal") != ordinal as i64 {
                return Err(anyhow!("Recovery input ordinal gap"));
            }
            let sealed = row.get::<Vec<u8>, _>("item");
            let item = codec.unseal(&sealed)?;
            // RECOVERY-MANIFEST-READ: reconstruction verifies both commitments;
            // save optimization never weakens the authoritative read path.
            if let Some(pairs) = &manifest {
                if pairs[ordinal].1 != recovery_digest(&sealed)
                    || pairs[ordinal].0 != recovery_item_digest(&item)?
                {
                    return Err(anyhow!("Recovery input manifest mismatch"));
                }
            }
            input.push(item);
        }
        FULL_READS.fetch_add(1, Ordering::Relaxed);
        FULL_READ_ROWS.fetch_add(input.len() as u64, Ordering::Relaxed);
        FULL_READ_US.fetch_add(micros(started), Ordering::Relaxed);
        value.as_object_mut().unwrap().remove("_recovery_input");
        value["input"] = Value::Array(input);
    }
    Ok(value)
}

/// Persist a run's recovery-input delta inside the caller's transaction and
/// return the metadata document to store under `key` in its place.
/// Unchanged items retain their ciphertext; append, replacement, compaction,
/// and truncation update only affected rows. The metadata reference is valid
/// only alongside the complete item set committed in the same transaction.
pub async fn save_run_input<C: ScopedCodec>(
    tx: &mut SqliteConnection,
    codec: &C,
    key: &str,
    value: &Value,
) -> Result<Value> {
    let previous = match sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
        .bind(key)
        .fetch_optional(&mut *tx)
        .await?
    {
        Some(raw) => codec.unseal(&raw)?.get("_recovery_input").cloned(),
        None => None,
    };
    save_run_input_after(tx, codec, key, value, previous.as_ref()).await
}

/// [`save_run_input`] for a caller that already read and unsealed the stored run metadata in
/// this same transaction, under the run's writer lock and with no write to `run:{id}` since
/// (the engine's run save reads it for its fences): `prior` is that metadata's
/// `_recovery_input` reference, `None` when there was no stored run or no split input.
pub async fn save_run_input_after<C: ScopedCodec>(
    tx: &mut SqliteConnection,
    codec: &C,
    key: &str,
    value: &Value,
    prior: Option<&Value>,
) -> Result<Value> {
    save_run_input_rows(tx, codec, key, value, prior, None).await
}

/// [`save_run_input_after`] for a caller that proved, in this transaction, that the stored
/// rows are exactly the ones `prior`'s manifest describes: the run's write counter, read
/// under its writer lock, equals the counter of a copy this process kept after its own
/// committed save or verified read (statement reduction S2, N2). `kept` is that copy. The rows
/// are then not read again; their hashes come from that manifest. Any other case (no manifest,
/// an older reference version) reads the rows as [`save_run_input_after`] does. The
/// authoritative read path (`read_document`) still checks every row against the manifest.
///
/// RUN-SAVE A3: `kept`'s input item at an ordinal is the decoded content of the stored row
/// there, whose content hash is the manifest's. An item of `value` equal to it (`serde_json`
/// equality: same keys and values; this workspace's maps are ordered, so equal items serialize
/// to the same bytes) therefore has that same hash, and it is not serialized and hashed again.
/// Any item that differs in any way, at any ordinal, is hashed, sealed and written as before.
pub async fn save_run_input_proven<C: ScopedCodec>(
    tx: &mut SqliteConnection,
    codec: &C,
    key: &str,
    value: &Value,
    prior: &Value,
    kept: &Value,
) -> Result<Value> {
    save_run_input_rows(tx, codec, key, value, Some(prior), Some(kept)).await
}

fn save_run_input_rows<'a, C: ScopedCodec>(
    tx: &'a mut SqliteConnection,
    codec: &'a C,
    key: &'a str,
    value: &'a Value,
    prior: Option<&'a Value>,
    proven: Option<&'a Value>,
) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
    webagent_boundary::future(async move {
        let started = Instant::now();
        let saved = save_run_input_rows_body(tx, codec, key, value, prior, proven).await;
        SAVE_ROWS_US.fetch_add(micros(started), Ordering::Relaxed);
        saved
    })
}
async fn save_run_input_rows_body<C: ScopedCodec>(
    tx: &mut SqliteConnection,
    codec: &C,
    key: &str,
    value: &Value,
    prior: Option<&Value>,
    proven: Option<&Value>,
) -> Result<Value> {
    let rid = value["id"]
        .as_str()
        .ok_or_else(|| anyhow!("Run has no id"))?;
    if key != format!("run:{rid}") {
        return Err(anyhow!("Recovery run identity mismatch"));
    }
    let input = value["input"]
        .as_array()
        .ok_or_else(|| anyhow!("Run has no input"))?;
    // N2: rows proven to be the ones the prior manifest describes are not read again.
    let known = prior
        .filter(|_| proven.is_some())
        .filter(|reference| reference["version"] == 1)
        .and_then(|reference| {
            let count = usize::try_from(reference["count"].as_u64()?).ok()?;
            recovery_manifest(reference, count).ok().flatten()
        });
    let first = prior.is_none();
    let proven_rows = known.is_some();
    let stored_rows;
    let mut previous_hashes = Vec::new();
    // RUN-SAVE A3: the kept copy's items, used only on the proven path and only when they match
    // the manifest one for one (always, for a copy kept at the proving counter; anything else
    // hashes every item as before).
    let mut kept_items: &[Value] = &[];
    if let Some(pairs) = known {
        stored_rows = pairs.len();
        if let Some(items) = proven
            .and_then(|kept| kept["input"].as_array())
            .filter(|items| items.len() == pairs.len())
        {
            kept_items = items.as_slice();
        }
        previous_hashes = pairs;
    } else {
        let rows =
            sqlx::query("SELECT ordinal,item FROM recovery_input WHERE run_id=? ORDER BY ordinal")
                .bind(rid)
                .fetch_all(&mut *tx)
                .await?;
        stored_rows = rows.len();
        // RECOVERY-MANIFEST-SAVE: verify every previous ciphertext against
        // sealed metadata before any mutation. Legacy records decrypt once to
        // establish content hashes; manifest-backed saves skip that decryption.
        let mut prior_manifest = None;
        if let Some(reference) = prior {
            if reference["version"] != 1 || reference["count"].as_u64() != Some(rows.len() as u64) {
                return Err(anyhow!("Incomplete or unsupported recovery input"));
            }
            prior_manifest = recovery_manifest(reference, rows.len())?;
        }
        previous_hashes.reserve(rows.len());
        for (ordinal, row) in rows.iter().enumerate() {
            if row.get::<i64, _>("ordinal") != ordinal as i64 {
                return Err(anyhow!("Recovery input ordinal gap"));
            }
            let sealed = row.get::<Vec<u8>, _>("item");
            let sealed_hash = recovery_digest(&sealed);
            let plain_hash = if let Some(pairs) = &prior_manifest {
                if pairs[ordinal].1 != sealed_hash {
                    return Err(anyhow!("Recovery input manifest mismatch"));
                }
                pairs[ordinal].0.clone()
            } else {
                recovery_item_digest(&codec.unseal(&sealed)?)?
            };
            previous_hashes.push((plain_hash, sealed_hash));
        }
    }
    let mut manifest = Vec::with_capacity(input.len());
    let (mut appended, mut replaced) = (0_u64, 0_u64);
    for (ordinal, item) in input.iter().enumerate() {
        if kept_items.get(ordinal) == Some(item) {
            // Equal to the stored row's content: its manifest pair still describes it.
            manifest.push(previous_hashes[ordinal].clone());
            continue;
        }
        let plain_hash = recovery_item_digest(item)?;
        if let Some(pair) = previous_hashes
            .get(ordinal)
            .filter(|pair| pair.0 == plain_hash)
        {
            manifest.push(pair.clone());
        } else {
            let sealed = codec.encode_user_record(item)?;
            manifest.push((plain_hash, recovery_digest(&sealed)));
            sqlx::query("INSERT INTO recovery_input(run_id,ordinal,item) VALUES(?,?,?) ON CONFLICT(run_id,ordinal) DO UPDATE SET item=excluded.item")
                .bind(rid).bind(ordinal as i64).bind(sealed).execute(&mut *tx).await?;
            if ordinal < stored_rows {
                replaced += 1;
            } else {
                appended += 1;
            }
        }
    }
    // The stored rows (read above in this transaction with ordinals 0..rows.len() and no gap,
    // or proven equal to the manifest's) end at `stored_rows`, and only ordinals below
    // input.len() were written since, so rows past the new input exist only when it got shorter.
    if stored_rows > input.len() {
        sqlx::query("DELETE FROM recovery_input WHERE run_id=? AND ordinal>=?")
            .bind(rid)
            .bind(input.len() as i64)
            .execute(&mut *tx)
            .await?;
    }
    let mut metadata = Value::Object(
        value
            .as_object()
            .ok_or_else(|| anyhow!("Invalid run document"))?
            .iter()
            .filter(|(key, _)| key.as_str() != "input")
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    );
    // Counted only for a save that reached its metadata (a refused save writes nothing).
    let deleted = stored_rows.saturating_sub(input.len()) as u64;
    let saves = if first {
        &SAVES_FIRST
    } else if proven_rows {
        &SAVES_PROVEN
    } else {
        &SAVES_UNPROVEN
    };
    saves.fetch_add(1, Ordering::Relaxed);
    ROWS_APPENDED.fetch_add(appended, Ordering::Relaxed);
    ROWS_REPLACED.fetch_add(replaced, Ordering::Relaxed);
    ROWS_DELETED.fetch_add(deleted, Ordering::Relaxed);
    if replaced > 0 || deleted > 0 {
        SAVES_WITH_EDITS.fetch_add(1, Ordering::Relaxed);
    }
    MANIFEST_ITEMS_MAX.fetch_max(manifest.len() as u64, Ordering::Relaxed);
    metadata["_recovery_input"] = json!({"version":1,"count":input.len(),"manifest":manifest});
    Ok(metadata)
}
