//! Notifications storage records on the storage handle, compiled outside the root package. Import the trait to call its methods on the root `Store`.
pub mod user_notices;

pub use user_notices::{add_notice_in, UserNotices};

/// Count one security event of `kind`; record an administrator alert when it reaches its live
/// threshold. Recording runs in the background so the request is not delayed.
pub fn alert(pool: &sqlx::SqlitePool, kind: &'static str) {
    let Some(raised) = webagent_notifications::alerts::hit(kind, webagent_host_core::now()) else {
        return;
    };
    tracing::warn!(target: "security", kind, count = raised.count, "administrator alert");
    let pool = pool.clone();
    tokio::spawn(async move {
        if webagent_notifications::alerts::deliver(&pool, &raised, webagent_host_core::now() as i64)
            .await
            .is_err()
        {
            tracing::error!("Administrator alert not recorded");
        }
    });
}
