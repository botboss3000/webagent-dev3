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
    use std::collections::{BTreeMap, BTreeSet};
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
    const OWNERS: [(&str, &str); 14] = [
        ("user_accounts", "account_rows.rs"),
        ("account_tiers", "account_tiers.rs"),
        ("tier_changes", "account_tiers.rs"),
        ("tier_change_counter", "account_tiers.rs"),
        ("account_tokens", "account_tokens.rs"),
        ("account_factors", "account_factors.rs"),
        ("account_passkeys", "account_passkeys.rs"),
        ("auth_ceremonies", "auth_ceremonies.rs"),
        ("password_reset_requests", "password_reset.rs"),
        ("mail_stage", "mail_stage.rs"),
        ("client_connections", "client_connections.rs"),
        ("client_connection_keys", "client_connections.rs"),
        ("client_sign_in_refusals", "client_connections.rs"),
        ("client_identities", "client_people.rs"),
    ];

    /// Tables that hold account records. No code outside this crate names one, except [`OUTSIDE`].
    const TABLES: [&str; 21] = [
        "user_accounts",
        "user_profiles",
        "account_instance",
        "account_tokens",
        "account_factors",
        "account_passkeys",
        "auth_ceremonies",
        "password_reset_requests",
        "mail_stage",
        "guest_creations",
        "guest_creation_days",
        "guest_details",
        "account_tiers",
        "tier_changes",
        "tier_change_counter",
        "push_device",
        "client_file",
        "client_connections",
        "client_connection_keys",
        "client_identities",
        "client_sign_in_refusals",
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
            "crates/modules/access/src/repository.rs",
            "'account_created'",
            Some(1),
            "the audit list mixes account and other events in one order",
        ),
        (
            "crates/modules/access/host-storage/src/accounts.rs",
            "\"auth:",
            Some(1),
            "the legacy registration policy document, not a sign-in record",
        ),
        (
            "crates/modules/storage/src/routing.rs",
            "\"auth:",
            Some(3),
            "the general record functions' refusal of sign-in records",
        ),
        (
            "crates/modules/storage/src/revisions.rs",
            "user_accounts",
            Some(6),
            "revision vector: caller and owner in one statement per model step",
        ),
        (
            "crates/modules/storage/src/revisions.rs",
            "account_instance",
            Some(10),
            "Storage owns this table and its triggers",
        ),
        (
            "crates/modules/notifications/src/push/store.rs",
            "push_device",
            None,
            "the table's declared writer; accounts depends on this crate",
        ),
        (
            "crates/modules/notifications/src/push/jobs.rs",
            "push_device",
            None,
            "push jobs are queued by joining their devices",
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

    /// The folder of the accounts' own file is named like the table. Exactly these texts, once each,
    /// are the folder: any other `user_accounts` in the file still counts as the table.
    const FOLDER_NAMES: &[(&str, &str)] = &[
        (
            "crates/modules/storage/src/pool.rs",
            "const APP_ACCOUNTS_DATABASE: &str = \"user_accounts/app_accounts/app_accounts.db\";",
        ),
        (
            "crates/modules/storage/src/pool.rs",
            "let accounts = family == Some(std::ffi::OsStr::new(\"user_accounts\"));",
        ),
    ];

    /// `code` of `file` without its [`FOLDER_NAMES`]; an entry not found exactly once is an error.
    fn without_folder_names(file: &str, mut code: String) -> Result<String, String> {
        for (_, text) in FOLDER_NAMES.iter().filter(|(of, _)| *of == file) {
            let count = code.matches(text).count();
            if count != 1 {
                return Err(format!("{file}: {text}: found {count} times, not once"));
            }
            code = code.replacen(text, "", 1);
        }
        Ok(code)
    }

    /// `code` without comment lines, on one line: statements may be split over lines.
    fn on_one_line(code: &str) -> String {
        code.lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .flat_map(str::split_whitespace)
            .collect::<Vec<_>>()
            .join(" ")
    }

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

    /// The access check takes equal stored bytes for an unchanged account
    /// (`webagent_access::account_looks`): a record is only ever replaced by a bound, freshly
    /// sealed one, never by a copy of an earlier one or a value made in the statement.
    #[test]
    fn a_record_is_only_replaced_by_a_newly_sealed_one() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/account_rows.rs");
        let code = production_part(&path, include_str!("account_rows.rs")).unwrap();
        let code = code.split_whitespace().collect::<Vec<_>>().join(" ");
        let mut replaced = 0;
        for (at, start) in code.match_indices("UPDATE user_accounts SET ") {
            let rest = &code[at + start.len()..];
            let set = &rest[..rest.find("WHERE").unwrap()];
            if let Some(value) = set.trim_start().strip_prefix("value=") {
                // `value=value` only takes the write lock; the bytes stay as they are.
                assert!(
                    value.starts_with('?') || value.starts_with("value "),
                    "{set}"
                );
                replaced += usize::from(value.starts_with('?'));
            }
            assert!(!set.contains(",value="), "{set}");
        }
        assert!(replaced >= 3, "the statements were not found");
    }

    #[test]
    fn the_boundary_guard_sees_reads_and_joins() {
        for (code, needle) in [
            (
                "SELECT 1 FROM agent_directory d, user_accounts u",
                "user_accounts",
            ),
            ("JOIN user_accounts u", "user_accounts"),
        ] {
            assert_eq!(mentions(code, needle), 1, "{code}");
        }
        for (code, needle) in [
            ("ON user_accounts_email", "user_accounts"),
            ("push_device_mail", "push_device"),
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

    /// Only the two folder names in `pool.rs` are let through: a statement on the table is still
    /// found there, beside them or in the place of one, and so is the folder's name elsewhere.
    #[test]
    fn the_folder_name_hides_no_use_of_the_table() {
        let file = "crates/modules/storage/src/pool.rs";
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../..")
            .join(file);
        let text = std::fs::read_to_string(&path).unwrap();
        let code = on_one_line(&production_part(&path, &text).unwrap());
        assert!(uses(&without_folder_names(file, code.clone()).unwrap()).is_empty());
        let table = "sqlx::query(\"SELECT value FROM user_accounts\")";
        let beside = without_folder_names(file, format!("{code} {table}")).unwrap();
        assert_eq!(uses(&beside), [("user_accounts", 1)]);
        let (_, folder) = FOLDER_NAMES[1];
        for changed in [code.replace(folder, table), format!("{code} {folder}")] {
            assert!(without_folder_names(file, changed).is_err());
        }
        let elsewhere = without_folder_names("src/app.rs", folder.to_owned()).unwrap();
        assert_eq!(uses(&elsewhere), [("user_accounts", 1)]);
    }

    /// The arguments of the call whose text after its opening bracket is `code`.
    fn arguments(code: &str) -> Vec<&str> {
        let (mut depth, mut start, mut quoted, mut escaped) = (0, 0, false, false);
        let mut all = Vec::new();
        for (at, letter) in code.char_indices() {
            if quoted {
                quoted = escaped || letter != '"';
                escaped = !escaped && letter == '\\';
                continue;
            }
            match letter {
                '"' => quoted = true,
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' if depth > 0 => depth -= 1,
                ',' | ')' if depth == 0 => {
                    all.push(code[start..at].trim());
                    start = at + 1;
                    if letter == ')' {
                        break;
                    }
                }
                _ => {}
            }
        }
        all
    }

    /// The one list of account events holds exactly the kinds that the code writes. A kind it
    /// lacks fails here, before the writer refuses it in the running app.
    #[test]
    fn every_kind_of_account_event_is_in_the_one_list() {
        // The functions that write an event, and which argument names its kind.
        let writers = [
            ("audit(", 2),
            ("audit_in(", 1),
            ("new_generation_in(", 2),
            ("audit_guest_retention(", 0),
        ];
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let mut files = Vec::new();
        for dir in ["src", "crates", "abilities"] {
            rust_files(&root.join(dir), &mut files);
        }
        let (mut written, mut wrong, mut statements) = (BTreeSet::new(), Vec::new(), 0);
        for path in files {
            let text = std::fs::read_to_string(&path).unwrap();
            let Some(code) = production_part(&path, &text) else {
                continue;
            };
            let code = on_one_line(&code);
            let own = path.starts_with(root.join("crates/modules/accounts"));
            if own {
                statements += code.matches("INTO events(").count();
            }
            // Other crates have an `audit` of their own.
            for (writer, place) in writers.iter().skip(usize::from(!own)) {
                for (at, _) in code.match_indices(writer) {
                    let before = &code[..at];
                    if before.ends_with("fn ")
                        || before.ends_with(|c: char| c.is_alphanumeric() || c == '_')
                    {
                        continue;
                    }
                    let given = arguments(&code[at + writer.len()..]);
                    let given = given.get(*place).copied().unwrap_or_default();
                    match given.strip_prefix('"').and_then(|k| k.strip_suffix('"')) {
                        Some(kind) => {
                            written.insert(kind.to_owned());
                        }
                        // A writer that hands its own argument on.
                        None if own && matches!(given, "kind" | "event") => {}
                        None => wrong.push(format!("{}: {writer}{given}", path.display())),
                    }
                }
            }
        }
        assert_eq!(wrong, Vec::<String>::new(), "name the kind in the call");
        assert_eq!(statements, 1, "only `audit` writes events");
        let listed = crate::account_database::EVENT_KINDS;
        let listed: BTreeSet<String> = listed.iter().map(|&kind| kind.to_owned()).collect();
        assert_eq!(written, listed);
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
        let mut wrong = Vec::new();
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
            let code = match without_folder_names(&name, on_one_line(&code)) {
                Ok(code) => code,
                Err(error) => {
                    wrong.push(error);
                    continue;
                }
            };
            for (needle, count) in uses(&code) {
                found.insert((name.clone(), needle), count);
            }
        }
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
