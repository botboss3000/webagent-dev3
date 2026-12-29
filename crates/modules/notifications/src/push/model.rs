//! Push jobs for model health outages: one job per outage per device, queued when the outage's
//! in-app notice is first created. Only the outage is pushed; recovery updates the in-app
//! notice and never sends a push. The job carries the health target and outage time so the
//! sender can check that the outage is still open before posting.
use anyhow::Result;
use sqlx::SqlitePool;

/// FNV-1a 64-bit hash of a health target, used in event ids and browser tags (targets contain
/// a control separator and are not URL-safe).
fn hash(text: &str) -> u64 {
    let mut hash: u64 = 1_469_598_103_934_665_603;
    for byte in text.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(1_099_511_628_211);
    }
    hash
}

/// The deduplication key of one model outage.
#[must_use]
pub fn event_id(target: &str, outage: i64) -> String {
    format!("model:{:016x}:{outage}", hash(target))
}

/// The browser place (tag) of a target's model problems: a newer outage replaces the one shown.
#[must_use]
pub fn place(target: &str) -> String {
    format!("model:{:016x}", hash(target))
}

/// Queue the outage notice for each device of `person` that is on and has the Model problem
/// switch on. `at` is the outage time (seconds). Jobs already queued for the same outage on the
/// same device are left alone. Returns how many jobs were queued.
pub async fn enqueue_problem(
    pool: &SqlitePool,
    target: &str,
    outage: i64,
    person: &str,
    at: i64,
) -> Result<u64> {
    super::jobs::enqueue_model_problem(pool, target, outage, person, at).await
}
