//! The one writer of `user_accounts` rows.
//!
//! Every change to an account row raises its plain `auth_epoch` in the same statement, so a
//! process that remembered an identity notices the change on its next indexed read. Writing the
//! table anywhere else fails `account_rows_have_one_writer` (code search over the workspace).
use anyhow::{ensure, Result};
use sqlx::{Row, SqliteConnection, SqlitePool};

/// Adds the plain columns to databases created before they existed: `auth_epoch` (new rows
/// start at 0), `is_test_account` (0 for every existing account), `widget_trial_started`
/// (none) and `email_lookup` (the keyed lookup value of the verified address; unique, none
/// until an address is verified).
pub(crate) async fn ensure_auth_epoch_column(pool: &SqlitePool) -> Result<()> {
    let columns = sqlx::query("PRAGMA table_info(user_accounts)")
        .fetch_all(pool)
        .await?;
    let has = |name: &str| {
        columns
            .iter()
            .any(|row| row.get::<String, _>("name") == name)
    };
    if !has("auth_epoch") {
        sqlx::query("ALTER TABLE user_accounts ADD COLUMN auth_epoch INTEGER NOT NULL DEFAULT 0")
            .execute(pool)
            .await?;
    }
    if !has("is_test_account") {
        sqlx::query(
            "ALTER TABLE user_accounts ADD COLUMN is_test_account INTEGER NOT NULL DEFAULT 0",
        )
        .execute(pool)
        .await?;
    }
    if !has("widget_trial_started") {
        sqlx::query("ALTER TABLE user_accounts ADD COLUMN widget_trial_started INTEGER")
            .execute(pool)
            .await?;
    }
    if !has("has_second_factor") {
        sqlx::query(
            "ALTER TABLE user_accounts ADD COLUMN has_second_factor INTEGER NOT NULL DEFAULT 0",
        )
        .execute(pool)
        .await?;
    }
    if !has("email_lookup") {
        sqlx::query("ALTER TABLE user_accounts ADD COLUMN email_lookup BLOB")
            .execute(pool)
            .await?;
    }
    sqlx::query(
        "CREATE UNIQUE INDEX IF NOT EXISTS user_accounts_email ON user_accounts(email_lookup) \
         WHERE email_lookup IS NOT NULL",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// Records that the account's widget trial started at `at` (Unix seconds), once: an account
/// that already has a start keeps it, so the trial never starts again. Raises `auth_epoch`
/// when it writes. Returns the stored start (`None`: no such account).
pub(crate) async fn start_widget_trial(
    pool: &SqlitePool,
    user_id: &str,
    at: i64,
) -> Result<Option<i64>> {
    sqlx::query(
        "UPDATE user_accounts SET widget_trial_started=?,auth_epoch=auth_epoch+1 \
         WHERE user_id=? AND widget_trial_started IS NULL",
    )
    .bind(at)
    .bind(user_id)
    .execute(pool)
    .await?;
    widget_trial_started(pool, user_id).await
}

/// When the account's widget trial started, from the plain column (no decryption).
pub(crate) async fn widget_trial_started(pool: &SqlitePool, user_id: &str) -> Result<Option<i64>> {
    let value: Option<Option<i64>> =
        sqlx::query_scalar("SELECT widget_trial_started FROM user_accounts WHERE user_id=?")
            .bind(user_id)
            .fetch_optional(pool)
            .await?;
    Ok(value.flatten())
}

/// Removes an account's row (an expired guest's); any remembered sign-in of it then finds no
/// row and ends. Returns whether a row was removed.
pub(crate) async fn delete(conn: &mut SqliteConnection, user_id: &str) -> Result<bool> {
    let changed = sqlx::query("DELETE FROM user_accounts WHERE user_id=?")
        .bind(user_id)
        .execute(conn)
        .await?
        .rows_affected();
    Ok(changed == 1)
}

/// Replaces an existing row's record (and username when given) and raises its `auth_epoch`.
pub(crate) async fn update(
    conn: &mut SqliteConnection,
    user_id: &str,
    username: Option<&str>,
    sealed: &[u8],
) -> Result<()> {
    let changed = sqlx::query(
        "UPDATE user_accounts SET value=?,username=COALESCE(?,username),auth_epoch=auth_epoch+1 \
         WHERE user_id=?",
    )
    .bind(sealed)
    .bind(username)
    .bind(user_id)
    .execute(conn)
    .await?
    .rows_affected();
    ensure!(changed == 1, "Account not found");
    Ok(())
}

/// Replaces the record together with its verified-address lookup value (`None` clears it) and
/// raises `auth_epoch`. The unique index refuses an address another account already holds.
pub(crate) async fn set_email(
    conn: &mut SqliteConnection,
    user_id: &str,
    sealed: &[u8],
    lookup: Option<&[u8]>,
) -> Result<()> {
    let changed = sqlx::query(
        "UPDATE user_accounts SET value=?,email_lookup=?,auth_epoch=auth_epoch+1 WHERE user_id=?",
    )
    .bind(sealed)
    .bind(lookup)
    .bind(user_id)
    .execute(conn)
    .await?
    .rows_affected();
    ensure!(changed == 1, "Account not found");
    Ok(())
}

/// Replaces the record together with its plain second-factor flag and raises `auth_epoch`.
pub(crate) async fn set_second_factor(
    conn: &mut SqliteConnection,
    user_id: &str,
    sealed: &[u8],
    enabled: bool,
) -> Result<()> {
    let changed = sqlx::query(
        "UPDATE user_accounts SET value=?,has_second_factor=?,auth_epoch=auth_epoch+1 \
         WHERE user_id=?",
    )
    .bind(sealed)
    .bind(i64::from(enabled))
    .bind(user_id)
    .execute(conn)
    .await?
    .rows_affected();
    ensure!(changed == 1, "Account not found");
    Ok(())
}

/// Whether the account asks for a second sign-in step, from the plain flag (no decryption).
pub(crate) async fn has_second_factor(pool: &SqlitePool, user_id: &str) -> Result<bool> {
    let value: Option<i64> =
        sqlx::query_scalar("SELECT has_second_factor FROM user_accounts WHERE user_id=?")
            .bind(user_id)
            .fetch_optional(pool)
            .await?;
    Ok(value == Some(1))
}

/// The account whose verified address has lookup value `lookup` (indexed, no decryption).
pub(crate) async fn user_for_email(
    conn: &mut SqliteConnection,
    lookup: &[u8],
) -> Result<Option<String>> {
    Ok(
        sqlx::query_scalar("SELECT user_id FROM user_accounts WHERE email_lookup=?")
            .bind(lookup)
            .fetch_optional(conn)
            .await?,
    )
}

/// Takes the database write lock on the row without changing it (no epoch change).
pub(crate) async fn lock(conn: &mut SqliteConnection, user_id: &str) -> Result<()> {
    sqlx::query("UPDATE user_accounts SET value=value WHERE user_id=?")
        .bind(user_id)
        .execute(conn)
        .await?;
    Ok(())
}

/// Creates a row; `or_ignore` keeps an existing row unchanged (startup import).
pub(crate) async fn insert(
    conn: &mut SqliteConnection,
    user_id: &str,
    username: &str,
    sealed: &[u8],
    or_ignore: bool,
) -> Result<()> {
    let statement = if or_ignore {
        "INSERT OR IGNORE INTO user_accounts(user_id,username,value) VALUES(?,?,?)"
    } else {
        "INSERT INTO user_accounts(user_id,username,value) VALUES(?,?,?)"
    };
    sqlx::query(statement)
        .bind(user_id)
        .bind(username)
        .bind(sealed)
        .execute(conn)
        .await?;
    Ok(())
}

/// Creates a test account's row: the plain `is_test_account` flag is set here, once, and no
/// other statement changes it (its sealed record carries the same flag).
pub(crate) async fn insert_test(
    conn: &mut SqliteConnection,
    user_id: &str,
    username: &str,
    sealed: &[u8],
) -> Result<()> {
    sqlx::query(
        "INSERT INTO user_accounts(user_id,username,value,is_test_account) VALUES(?,?,?,1)",
    )
    .bind(user_id)
    .bind(username)
    .bind(sealed)
    .execute(conn)
    .await?;
    Ok(())
}

/// Every test account's id, from the plain flag (no decryption).
pub(crate) async fn test_account_ids(pool: &SqlitePool) -> Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT user_id FROM user_accounts WHERE is_test_account=1 ORDER BY user_id",
    )
    .fetch_all(pool)
    .await?)
}

/// The account's record and `auth_epoch` read in one statement, so the pair is consistent.
pub(crate) async fn record_with_epoch(
    pool: &SqlitePool,
    user_id: &str,
) -> Result<Option<(Vec<u8>, Option<i64>)>> {
    Ok(
        sqlx::query_as("SELECT value,auth_epoch FROM user_accounts WHERE user_id=?")
            .bind(user_id)
            .fetch_optional(pool)
            .await?,
    )
}

/// One indexed read per request: the account's `auth_epoch` while the sign-in record `key`
/// still holds exactly `record` (its sealed bytes, compared without decrypting); `None` when
/// the sign-in was deleted or rewritten, the account is gone or has no epoch.
pub(crate) async fn sign_in_epoch(
    pool: &SqlitePool,
    user_id: &str,
    key: &str,
    record: &[u8],
) -> Result<Option<i64>> {
    let value: Option<Option<i64>> = sqlx::query_scalar(
        "SELECT auth_epoch FROM user_accounts WHERE user_id=? \
         AND EXISTS(SELECT 1 FROM docs WHERE key=? AND value=?)",
    )
    .bind(user_id)
    .bind(key)
    .bind(record)
    .fetch_optional(pool)
    .await?;
    Ok(value.flatten())
}

/// The account's current `auth_epoch`; `None` when the row or its value is missing, which
/// callers treat as changed (fail closed).
pub(crate) async fn auth_epoch(pool: &SqlitePool, user_id: &str) -> Result<Option<i64>> {
    let value: Option<Option<i64>> =
        sqlx::query_scalar("SELECT auth_epoch FROM user_accounts WHERE user_id=?")
            .bind(user_id)
            .fetch_optional(pool)
            .await?;
    Ok(value.flatten())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    /// Statement prefixes that write a table (followed by the table name).
    const WRITES: [&str; 5] = [
        "UPDATE ",
        "DELETE FROM ",
        "INSERT INTO ",
        "INSERT OR IGNORE INTO ",
        "REPLACE INTO ",
    ];
    /// Account tables and the one file allowed to write each outside tests.
    const OWNERS: [(&str, &str); 7] = [
        ("user_accounts", "account_rows.rs"),
        ("account_tiers", "account_tiers.rs"),
        ("account_tokens", "account_tokens.rs"),
        ("account_factors", "account_factors.rs"),
        ("account_passkeys", "account_passkeys.rs"),
        ("auth_ceremonies", "auth_ceremonies.rs"),
        ("password_reset_requests", "password_reset.rs"),
    ];

    /// Tables that hold account records. No code outside this crate names one, except [`OUTSIDE`].
    const TABLES: [&str; 12] = [
        "user_accounts",
        "user_profiles",
        "account_instance",
        "account_tokens",
        "account_factors",
        "account_passkeys",
        "auth_ceremonies",
        "password_reset_requests",
        "guest_creations",
        "guest_creation_days",
        "account_tiers",
        "push_device",
    ];
    /// Repository functions that take a caller's own app.db transaction, so each use mixes
    /// account rows with the caller's.
    const BORROWED: [&str; 4] = [
        "account_state_in",
        "initialize_admin_assignment_in",
        "initialize_tier_assignment_in",
        "create_admin_in",
    ];
    /// Account records reached through the generic document store or the audit log.
    const TEXTS: [&str; 6] = [
        "\"auth:",
        "'auth:",
        ".get(&auth_key)",
        ".get(\"admin\")",
        ".delete(\"admin\")",
        "'account_created'",
    ];
    /// `docs` statements of a file that also names `auth_key`: sign-in records read by SQL.
    const DOCS_BY_AUTH_KEY: &str = "docs by auth_key";

    /// Every use of account records outside this crate: file, what it uses, how often (`None`:
    /// any number) and why it may.
    const OUTSIDE: &[(&str, &str, Option<usize>, &str)] = &[
        (
            "crates/modules/access/src/authority.rs",
            "user_accounts",
            Some(1),
            "the access decision reads account and directory owner in one snapshot",
        ),
        (
            "crates/modules/access/src/repository.rs",
            "user_accounts",
            Some(1),
            "foreign key of the legacy app.db agent_memberships",
        ),
        (
            "crates/modules/access/src/repository.rs",
            "initialize_admin_assignment_in",
            Some(1),
            "start-up repair: assignment, app.db membership and marker commit together",
        ),
        (
            "crates/modules/access/src/repository.rs",
            "'account_created'",
            Some(1),
            "the audit list mixes account and other events in one order",
        ),
        (
            "crates/modules/access/host-storage/src/accounts.rs",
            "create_admin_in",
            Some(1),
            "first-run setup commits the administrator and its app.db membership together",
        ),
        (
            "crates/modules/access/host-storage/src/accounts.rs",
            "\"auth:",
            Some(1),
            "the legacy registration policy document, not a sign-in record",
        ),
        (
            "crates/modules/engine/host/services.rs",
            "account_state_in",
            Some(1),
            "the administrator check runs under the write lock of the setting it guards",
        ),
        (
            "crates/modules/storage/host/src/account_levels.rs",
            "initialize_tier_assignment_in",
            Some(1),
            "one-time repair that commits with its app.db marker",
        ),
        (
            "crates/modules/storage/src/revisions.rs",
            "user_accounts",
            Some(8),
            "revision vector: one statement and one snapshot per model step",
        ),
        (
            "crates/modules/storage/src/revisions.rs",
            "account_instance",
            Some(12),
            "Storage owns this table and its triggers",
        ),
        (
            "crates/modules/notifications/src/push/store.rs",
            "push_device",
            None,
            "the table's declared writer; accounts depends on this crate",
        ),
        (
            "crates/modules/notifications/src/push/store.rs",
            DOCS_BY_AUTH_KEY,
            Some(3),
            "a device exists only while its sign-in does",
        ),
        (
            "crates/modules/notifications/src/push/jobs.rs",
            "push_device",
            None,
            "push jobs are queued by joining their devices",
        ),
        (
            "crates/modules/notifications/src/push/jobs.rs",
            DOCS_BY_AUTH_KEY,
            Some(1),
            "the clean-up ends devices whose sign-in is gone",
        ),
        (
            "src/api/chat.rs",
            "\"auth:",
            Some(1),
            "prefix check that sends sign-ins to the repository",
        ),
        (
            "src/api/chat.rs",
            ".get(&auth_key)",
            Some(1),
            "website widget credentials only",
        ),
        (
            "src/api/embed.rs",
            ".get(&auth_key)",
            Some(1),
            "a website widget credential",
        ),
        (
            "crates/modules/browser/host/browser.rs",
            "\"auth:",
            Some(1),
            "prefix check only",
        ),
        (
            "crates/modules/administration/host/api/supply_chain.rs",
            "\"auth:",
            Some(2),
            "test module behind a combined cfg, which production_part keeps",
        ),
    ];

    fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                if !matches!(name.as_str(), "target" | "tests" | ".git" | "node_modules") {
                    rust_files(&path, out);
                }
            } else if name.ends_with(".rs") {
                out.push(path);
            }
        }
    }

    /// The file without its test-only code: test files are skipped whole, and each item marked
    /// `#[cfg(test)]` (an inline `mod tests { .. }`, a helper `fn`, a `mod x;` line) is removed.
    fn production_part(path: &Path, text: &str) -> Option<String> {
        let name = path.file_name()?.to_string_lossy();
        if name == "tests.rs" || name.ends_with("_tests.rs") || name == "fixtures.rs" {
            return None;
        }
        let mut kept = String::new();
        let mut rest = text;
        while let Some(start) = rest.find("#[cfg(test)]") {
            kept.push_str(&rest[..start]);
            let item = &rest[start + "#[cfg(test)]".len()..];
            rest = match (item.find(';'), item.find('{')) {
                (Some(semi), Some(open)) if semi < open => &item[semi + 1..],
                (Some(semi), None) => &item[semi + 1..],
                (_, Some(open)) => {
                    let mut depth = 0usize;
                    let mut end = item.len();
                    for (offset, byte) in item[open..].bytes().enumerate() {
                        match byte {
                            b'{' => depth += 1,
                            b'}' => {
                                depth -= 1;
                                if depth == 0 {
                                    end = open + offset + 1;
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    &item[end..]
                }
                (None, None) => "",
            };
        }
        kept.push_str(rest);
        Some(kept)
    }

    /// How often `code` names `needle` as a whole word where the needle begins or ends like one
    /// (`user_accounts_email` does not name `user_accounts`). A table's name right after `::` or
    /// `fn ` is a Rust function's, not the table's.
    fn mentions(code: &str, needle: &str) -> usize {
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let opens_word = needle.starts_with(word);
        let closes_word = needle.ends_with(word);
        let table = TABLES.contains(&needle);
        code.match_indices(needle)
            .filter(|(at, found)| {
                let (before, after) = (&code[..*at], &code[at + found.len()..]);
                !(opens_word && before.ends_with(word)
                    || closes_word && after.starts_with(word)
                    || table && (before.ends_with("::") || before.ends_with("fn ")))
            })
            .count()
    }

    /// What `code` (production part, comments dropped, whitespace collapsed) uses of the account
    /// records, with counts.
    fn uses(code: &str) -> Vec<(&'static str, usize)> {
        let mut found: Vec<(&'static str, usize)> = TABLES
            .into_iter()
            .chain(BORROWED)
            .chain(TEXTS)
            .map(|needle| (needle, mentions(code, needle)))
            .collect();
        if mentions(code, "auth_key") > 0 {
            let statements: usize = ["FROM docs", "INTO docs", "UPDATE docs"]
                .into_iter()
                .map(|statement| mentions(code, statement))
                .sum();
            found.push((DOCS_BY_AUTH_KEY, statements));
        }
        found.retain(|(_, count)| *count > 0);
        found
    }

    #[test]
    fn test_items_are_removed_and_production_code_kept() {
        let text = "#[cfg(test)]\nmod a;\nfn keep1() {}\n#[cfg(test)]\nmod tests {\n fn x() { if y { } }\n}\nfn keep2() {}\n";
        let kept = production_part(Path::new("lib.rs"), text).unwrap();
        assert!(kept.contains("keep1") && kept.contains("keep2"));
        assert!(!kept.contains("fn x"));
    }

    #[test]
    fn account_rows_have_one_writer() {
        let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
        let root = manifest.join("../../..");
        let mut files = Vec::new();
        for dir in ["src", "crates", "abilities"] {
            rust_files(&root.join(dir), &mut files);
        }
        assert!(files.len() > 100, "workspace sources not found");
        let mut offenders = Vec::new();
        for path in files {
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let Some(code) = production_part(&path, &text) else {
                continue;
            };
            // Statements may be split over lines: compare with whitespace collapsed.
            let code = code.split_whitespace().collect::<Vec<_>>().join(" ");
            for (table, owner) in OWNERS {
                let own = manifest.join("src").join(owner).canonicalize().unwrap();
                if path.canonicalize().ok().as_deref() == Some(own.as_path()) {
                    continue;
                }
                // The table name must end there (`user_accounts_x` is another table).
                let writes = WRITES.iter().any(|write| {
                    code.match_indices(&format!("{write}{table}"))
                        .any(|(at, found)| {
                            !code[at + found.len()..]
                                .starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                        })
                });
                if writes {
                    offenders.push(format!("{table}: {}", path.display()));
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "account tables written outside their one writer (user_accounts: auth_epoch would \
             not move): {offenders:?}"
        );
    }

    #[test]
    fn the_boundary_guard_sees_reads_joins_and_borrowed_transactions() {
        for (code, needle) in [
            (
                "SELECT 1 FROM agent_directory d, user_accounts u",
                "user_accounts",
            ),
            ("JOIN user_accounts u", "user_accounts"),
            (".account_state_in(&mut tx", "account_state_in"),
        ] {
            assert_eq!(mentions(code, needle), 1, "{code}");
        }
        for (code, needle) in [
            ("ON user_accounts_email", "user_accounts"),
            ("push_device_mail", "push_device"),
            ("queue_account_state_input", "account_state_in"),
            ("pub async fn guest_creations(", "guest_creations"),
            ("api::guest_creations(", "guest_creations"),
        ] {
            assert_eq!(mentions(code, needle), 0, "{code}");
        }
        assert_eq!(
            uses("bind(&device.auth_key) SELECT 1 FROM docs WHERE key=?"),
            [(DOCS_BY_AUTH_KEY, 1)]
        );
        assert!(uses("SELECT 1 FROM docs WHERE key=?").is_empty());
    }

    /// Account records are reached through [`crate::Repository`], so they can move to their own
    /// database without a search through the app. This search compares every other use with
    /// [`OUTSIDE`] in both directions: a new use, one more use and an entry no longer needed all
    /// fail. Account transactions need no search: [`crate::AccountTransaction`] keeps its
    /// connection private.
    ///
    /// It cannot see a table name put together at run time, a sign-in key held under another
    /// variable name and passed to the generic document store, which pool a push route opens its
    /// transaction on, or mixed transactions inside this crate.
    #[test]
    fn account_records_are_reached_only_through_accounts() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let mut files = Vec::new();
        for dir in ["src", "crates", "abilities"] {
            rust_files(&root.join(dir), &mut files);
        }
        assert!(files.len() > 100, "workspace sources not found");
        let mut found: BTreeMap<(String, &str), usize> = BTreeMap::new();
        for path in files {
            let name = path
                .strip_prefix(&root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            // `*_tests` folders hold test code that carries no cfg marker of its own.
            if name.starts_with("crates/modules/accounts/") || name.contains("_tests/") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let Some(code) = production_part(&path, &text) else {
                continue;
            };
            let code = code
                .lines()
                .filter(|line| !line.trim_start().starts_with("//"))
                .flat_map(str::split_whitespace)
                .collect::<Vec<_>>()
                .join(" ");
            for (needle, count) in uses(&code) {
                found.insert((name.clone(), needle), count);
            }
        }
        let mut wrong = Vec::new();
        for (file, needle, allowed, reason) in OUTSIDE {
            let count = found.remove(&((*file).to_owned(), *needle)).unwrap_or(0);
            if count == 0 || allowed.is_some_and(|allowed| allowed != count) {
                wrong.push(format!(
                    "{file}: {needle}: {count} uses, listed {allowed:?} ({reason})"
                ));
            }
        }
        for ((file, needle), count) in found {
            wrong.push(format!("{file}: {needle}: {count} uses, not listed"));
        }
        assert!(
            wrong.is_empty(),
            "account records are reached through webagent_accounts::Repository; add a function \
             there, or list the exception with its reason (docs/workflow-foundation.md): \
             {wrong:#?}"
        );
    }
}
