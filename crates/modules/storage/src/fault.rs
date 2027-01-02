//! Tells a failure of the app's own database apart from every other error, for callers that
//! must name it as such or wait it out.

/// SQLite's primary result codes for a database or table another connection keeps locked.
const LOCKED: [i32; 2] = [5, 6];

/// Whether `error` came from one of the app's databases, busy or broken.
pub fn database(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| cause.is::<sqlx::Error>()) || slots_busy(error)
}

/// Whether `error` is a temporary shortage: no free connection, no free account slot, no thread
/// for a connection (os error 11), or a lock held past the busy timeout. Wider by that lock than
/// `webagent_host_core::retryable_capacity`, which answers whole requests. The refused statement changed nothing. Earlier statements of the
/// same operation may have, so repeating more than that statement is the caller's decision.
pub fn busy(error: &anyhow::Error) -> bool {
    slots_busy(error)
        || error
            .chain()
            .any(|cause| match cause.downcast_ref::<sqlx::Error>() {
                Some(sqlx::Error::PoolTimedOut) => true,
                Some(sqlx::Error::Io(io)) => io.raw_os_error() == Some(11),
                // SQLite reports extended codes; the low byte is the primary one.
                Some(sqlx::Error::Database(error)) => error
                    .code()
                    .and_then(|code| code.parse::<i32>().ok())
                    .is_some_and(|code| LOCKED.contains(&(code & 0xff))),
                _ => false,
            })
}

/// For a list that leaves out what it cannot read: gives `error` back when the database itself is
/// at fault, and fails with it when it is only [`busy`], which says nothing about the data.
pub fn unless_busy(error: anyhow::Error) -> anyhow::Result<anyhow::Error> {
    if busy(&error) {
        Err(error)
    } else {
        Ok(error)
    }
}

fn slots_busy(error: &anyhow::Error) -> bool {
    error.downcast_ref::<crate::pool::Busy>().is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_goes_on_past_a_broken_database_and_stops_at_a_busy_one() {
        assert!(unless_busy(sqlx::Error::PoolTimedOut.into()).is_err());
        assert!(unless_busy(crate::pool::Busy.into()).is_err());
        assert!(unless_busy(sqlx::Error::RowNotFound.into()).is_ok());
    }

    #[test]
    fn a_shortage_is_busy_and_a_broken_database_is_only_a_database_error() {
        for error in [
            anyhow::Error::from(sqlx::Error::PoolTimedOut),
            anyhow::Error::from(sqlx::Error::PoolTimedOut).context("reading the run"),
            anyhow::Error::new(crate::pool::Busy),
        ] {
            assert!(busy(&error) && database(&error), "{error:#}");
        }
        let closed = anyhow::Error::from(sqlx::Error::PoolClosed);
        assert!(database(&closed) && !busy(&closed));
        // The same words without the typed cause prove nothing.
        let text = anyhow::anyhow!("pool timed out while waiting for an open connection");
        assert!(!database(&text) && !busy(&text));
    }

    #[tokio::test]
    async fn a_lock_held_past_the_timeout_is_busy_and_a_bad_statement_is_not() {
        let folder = tempfile::tempdir().unwrap();
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(folder.path().join("a.db"))
            .create_if_missing(true)
            .busy_timeout(std::time::Duration::ZERO);
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(options)
            .await
            .unwrap();
        sqlx::raw_sql("CREATE TABLE t(x)")
            .execute(&pool)
            .await
            .unwrap();
        let mut writer = pool.acquire().await.unwrap();
        sqlx::raw_sql("BEGIN IMMEDIATE")
            .execute(&mut *writer)
            .await
            .unwrap();
        let locked = sqlx::query("INSERT INTO t VALUES(1)")
            .execute(&pool)
            .await
            .unwrap_err();
        assert!(busy(&locked.into()));
        let wrong = sqlx::query("SELECT y FROM t")
            .execute(&pool)
            .await
            .unwrap_err();
        let wrong = anyhow::Error::from(wrong);
        assert!(database(&wrong) && !busy(&wrong));
        sqlx::raw_sql("ROLLBACK")
            .execute(&mut *writer)
            .await
            .unwrap();
    }
}
