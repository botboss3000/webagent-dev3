use super::*;
use std::path::{Path, PathBuf};

async fn pool(root: &Path, name: &str) -> SqlitePool {
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(root.join(name))
        .create_if_missing(true)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        .busy_timeout(std::time::Duration::from_secs(5));
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .unwrap();
    sqlx::query("CREATE TABLE IF NOT EXISTS docs (key TEXT PRIMARY KEY, value BLOB NOT NULL)")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

async fn agent_pool(root: &Path, name: &str) -> SqlitePool {
    let pool = pool(root, name).await;
    sqlx::raw_sql("CREATE TABLE IF NOT EXISTS agent_memberships(user_id TEXT NOT NULL,agent_id TEXT NOT NULL,value BLOB NOT NULL,PRIMARY KEY(user_id,agent_id));
        CREATE TABLE IF NOT EXISTS agents(id TEXT PRIMARY KEY, name TEXT NOT NULL, description TEXT NOT NULL,
        provider TEXT NOT NULL, model TEXT NOT NULL, status TEXT NOT NULL, metadata BLOB NOT NULL,
        revision INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS agent_connections(id TEXT PRIMARY KEY, agent_id TEXT NOT NULL,
        connection_type TEXT NOT NULL, section TEXT NOT NULL, enabled INTEGER NOT NULL, config BLOB NOT NULL,
        revision INTEGER NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL);")
        .execute(&pool)
        .await
        .unwrap();
    pool
}

async fn run(pool: &SqlitePool, sql: &str) {
    sqlx::raw_sql(sql).execute(pool).await.unwrap();
}

#[tokio::test]
async fn session_families_move_their_own_counter_in_the_writing_transaction() {
    let root = tempfile::tempdir().unwrap();
    let user = pool(root.path(), "user.db").await;
    // A session written before the triggers existed is seeded, not missing.
    run(&user, "INSERT INTO docs VALUES('session:old',x'01')").await;
    install_user(&user).await.unwrap();
    install_user(&user).await.unwrap();
    assert_eq!(
        session(&user, "old").await,
        Some(SessionRevisions {
            record: 0,
            mode: 0,
            abilities: 0
        })
    );
    // Another process: a second pool on the same file.
    let other = pool(root.path(), "user.db").await;
    run(&other, "INSERT INTO docs VALUES('session:s1',x'01')").await;
    let first = session(&user, "s1").await.unwrap();
    assert_eq!(first.record, 1);
    // Locks change nothing.
    run(&other, "UPDATE docs SET value=value WHERE key='session:s1'").await;
    run(&other, "UPDATE docs SET key=key WHERE key='session:s1'").await;
    assert_eq!(session(&user, "s1").await, Some(first));
    // Every write form moves the record counter (a replace may move it more than once).
    let mut last = first;
    for sql in [
        "UPDATE docs SET value=x'02' WHERE key='session:s1'",
        "INSERT OR REPLACE INTO docs VALUES('session:s1',x'03')",
        "INSERT INTO docs VALUES('session:s1',x'04') ON CONFLICT(key) DO UPDATE SET value=excluded.value",
    ] {
        run(&other, sql).await;
        let now = session(&user, "s1").await.unwrap();
        assert!(now.record > last.record && now.mode == 0 && now.abilities == 0, "{sql}");
        last = now;
    }
    run(&other, "INSERT INTO docs VALUES('session_mode:s1',x'01')").await;
    run(
        &other,
        "UPDATE docs SET value=x'02' WHERE key='session_mode:s1'",
    )
    .await;
    run(
        &other,
        "INSERT INTO docs VALUES('session_ability_state:s1',x'01')",
    )
    .await;
    let now = session(&user, "s1").await.unwrap();
    assert_eq!((now.record, now.mode, now.abilities), (last.record, 2, 1));
    // Another session and unrelated keys leave s1 alone.
    run(&other, "INSERT INTO docs VALUES('session:s2',x'01'); INSERT INTO docs VALUES('session_chat_controls:s1',x'01'); INSERT INTO docs VALUES('run:s1',x'01')").await;
    assert_eq!(session(&user, "s1").await, Some(now));
    // A rolled-back write moves nothing.
    let mut tx = other.begin().await.unwrap();
    sqlx::query("UPDATE docs SET value=x'09' WHERE key='session:s1'")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(session(&user, "s1").await, Some(now));
    run(&other, "DELETE FROM docs WHERE key='session:s1'").await;
    assert_eq!(session(&user, "s1").await.unwrap().record, now.record + 1);
    // A renamed key moves both sessions.
    run(
        &other,
        "UPDATE docs SET key='session:s3' WHERE key='session:s2'",
    )
    .await;
    assert_eq!(session(&user, "s2").await.unwrap().record, 2);
    assert_eq!(session(&user, "s3").await.unwrap().record, 1);
}

#[tokio::test]
async fn missing_revisions_read_as_unknown() {
    let root = tempfile::tempdir().unwrap();
    let bare = pool(root.path(), "bare.db").await;
    assert_eq!(session(&bare, "s1").await, None);
    assert_eq!(agent(&bare).await, None);
    assert_eq!(model_catalog(&bare).await, None);
    assert_eq!(platform_catalog(&bare).await, None);
    assert_eq!(agent_revision(&bare).await, None);
    assert_eq!(principals(&bare, &bare, "u", "a").await, None);
    install_user(&bare).await.unwrap();
    assert_eq!(session(&bare, "never-written").await, None);
}

#[tokio::test]
async fn agent_epoch_moves_with_every_agent_family() {
    let root = tempfile::tempdir().unwrap();
    let pool = agent_pool(root.path(), "agent.db").await;
    install_agent(&pool).await.unwrap();
    install_agent(&pool).await.unwrap();
    let other = agent_pool(root.path(), "agent.db").await;
    let steps: [(&str, bool); 19] = [
        ("INSERT INTO agents VALUES('a','A','','p','m','active',x'01',1,0,0)", true),
        ("UPDATE agents SET revision=revision WHERE id='a'", false),
        ("UPDATE agents SET updated_at=5 WHERE id='a'", false),
        ("UPDATE agents SET metadata=x'02' WHERE id='a'", true),
        ("UPDATE agents SET status='archived',revision=revision+1 WHERE id='a'", true),
        ("UPDATE agents SET provider='q',model='n' WHERE id='a'", true),
        ("INSERT INTO agent_memberships VALUES('u','a',x'01')", true),
        ("UPDATE agent_memberships SET value=x'02' WHERE user_id='u'", true),
        ("INSERT INTO agent_memberships VALUES('u','a',x'03') ON CONFLICT(user_id,agent_id) DO UPDATE SET value=excluded.value", true),
        ("DELETE FROM agent_memberships WHERE user_id='u'", true),
        ("INSERT INTO agent_connections VALUES('ability:x','a','x','ability',1,x'01',1,0,0)", true),
        ("UPDATE agent_connections SET enabled=0 WHERE id='ability:x'", true),
        ("UPDATE agent_connections SET updated_at=9 WHERE id='ability:x'", false),
        ("DELETE FROM agent_connections", true),
        ("INSERT INTO docs VALUES('main_chat',x'01')", true),
        ("UPDATE docs SET value=x'02' WHERE key='main_chat'", true),
        ("INSERT INTO docs VALUES('agent:a:memory',x'01')", false),
        ("DELETE FROM docs WHERE key='main_chat'", true),
        ("DELETE FROM agents WHERE id='a'", true),
    ];
    let mut last = agent(&pool).await.unwrap();
    for (sql, expect) in steps {
        run(&other, sql).await;
        let now = agent(&pool).await.unwrap();
        assert_eq!(now != last, expect, "{sql}");
        last = now;
    }
}

#[tokio::test]
async fn model_catalog_revision_moves_only_with_the_catalog_document() {
    let root = tempfile::tempdir().unwrap();
    let app = pool(root.path(), "app.db").await;
    install_app(&app).await.unwrap();
    assert_eq!(model_catalog(&app).await, Some(0));
    let other = pool(root.path(), "app.db").await;
    run(
        &other,
        "INSERT INTO docs VALUES('model_selection:catalog:v1',x'01')",
    )
    .await;
    run(
        &other,
        "UPDATE docs SET value=value WHERE key='model_selection:catalog:v1'",
    )
    .await;
    run(&other, "INSERT INTO docs VALUES('other',x'01')").await;
    assert_eq!(model_catalog(&app).await, Some(1));
    run(
        &other,
        "UPDATE docs SET value=x'02' WHERE key='model_selection:catalog:v1'",
    )
    .await;
    run(
        &other,
        "DELETE FROM docs WHERE key='model_selection:catalog:v1'",
    )
    .await;
    assert_eq!(model_catalog(&app).await, Some(3));
}

#[tokio::test]
async fn principals_read_owner_and_both_epochs_or_nothing() {
    let root = tempfile::tempdir().unwrap();
    let app = pool(root.path(), "app.db").await;
    run(&app, "CREATE TABLE agent_directory(id TEXT PRIMARY KEY, owner_id TEXT NOT NULL);
        CREATE TABLE user_accounts(user_id TEXT PRIMARY KEY, auth_epoch INTEGER NOT NULL DEFAULT 0);
        INSERT INTO agent_directory VALUES('a','owner'); INSERT INTO user_accounts VALUES('caller',3);
        INSERT INTO user_accounts VALUES('owner',7);").await;
    // No account instances yet (`install_accounts` not run): unknown.
    assert_eq!(principals(&app, &app, "caller", "a").await, None);
    run(&app, "DELETE FROM user_accounts WHERE user_id='owner'").await;
    install_accounts(&app).await.unwrap();
    // The owner's account is missing: unknown.
    assert_eq!(principals(&app, &app, "caller", "a").await, None);
    run(&app, "INSERT INTO user_accounts VALUES('owner',7)").await;
    assert_eq!(
        principals(&app, &app, "caller", "a").await,
        Some(Principals {
            owner_id: "owner".into(),
            caller_epoch: 3,
            owner_epoch: 7,
            caller_instance: 1,
            owner_instance: 2,
        })
    );
    assert_eq!(principals(&app, &app, "nobody", "a").await, None);
    assert_eq!(principals(&app, &app, "caller", "missing").await, None);
}

/// Statements that would write a revision outside its triggers, or remove the triggers or the
/// tables they watch. Only `revisions.rs` may contain them outside tests.
const FORBIDDEN: [&str; 51] = [
    "INTO run_changes",
    "UPDATE run_changes",
    "DELETE FROM run_changes",
    "DROP TABLE run_changes",
    "INTO agent_instance",
    "UPDATE agent_instance",
    "DELETE FROM agent_instance",
    "DROP TABLE agent_instance",
    "INTO account_instance",
    "UPDATE account_instance",
    "DELETE FROM account_instance",
    "DROP TABLE account_instance",
    "INTO session_access",
    "UPDATE session_access",
    "DELETE FROM session_access",
    "DROP TABLE session_access",
    "INTO session_revisions",
    "UPDATE session_revisions",
    "DELETE FROM session_revisions",
    "INTO agent_epoch",
    "UPDATE agent_epoch",
    "DELETE FROM agent_epoch",
    "INTO plain_revisions",
    "UPDATE plain_revisions",
    "DELETE FROM plain_revisions",
    "DROP TABLE session_revisions",
    "DROP TABLE agent_epoch",
    "DROP TABLE plain_revisions",
    "DROP TRIGGER rev_",
    "DROP TRIGGER IF EXISTS rev_",
    "TRIGGER IF NOT EXISTS rev_",
    "CREATE TRIGGER rev_",
    "DROP TABLE docs",
    "DROP TABLE agents",
    "DROP TABLE agent_memberships",
    "DROP TABLE agent_connections",
    "INTO session_index",
    "UPDATE session_index",
    "DELETE FROM session_index",
    "DROP TABLE session_index",
    "INTO run_revisions",
    "UPDATE run_revisions",
    "DELETE FROM run_revisions",
    "DROP TABLE run_revisions",
    "DROP TABLE recovery_input",
    "DROP TABLE IF EXISTS recovery_input",
    "DROP TABLE IF EXISTS docs",
    "INTO doc_owner",
    "UPDATE doc_owner",
    "DELETE FROM doc_owner",
    "DROP TABLE doc_owner",
];

/// One use each of a forbidden statement in one file: the end of the file's path, the statement and
/// why it may. A second use there, or the statement anywhere else, is still reported.
const ALLOWED_ONCE: &[(&str, &str, &str)] = &[(
    "crates/modules/access/src/repository.rs",
    "DROP TABLE agent_memberships",
    "rebuilds the legacy table in app.db; the revision triggers are on the agent databases' table",
)];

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

/// The file without its test-only code (same rule as the accounts guard).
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

/// Offenders among `files`: production code outside `own` containing a forbidden statement
/// (case-insensitive, whitespace collapsed, `IF EXISTS` variants included).
fn offenders(files: &[PathBuf], own: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for path in files {
        if path.canonicalize().ok().as_deref() == Some(own) {
            continue;
        }
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let Some(code) = production_part(path, &text) else {
            continue;
        };
        let mut code = code
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_uppercase()
            .replace("DROP TABLE IF EXISTS ", "DROP TABLE ")
            .replace("INSERT OR IGNORE INTO ", "INTO ")
            .replace("INSERT OR REPLACE INTO ", "INTO ");
        for (file, statement, _) in ALLOWED_ONCE {
            if path.ends_with(file) {
                code = code.replacen(&statement.to_uppercase(), "", 1);
            }
        }
        if FORBIDDEN
            .iter()
            .any(|statement| code.contains(&statement.to_uppercase()))
        {
            found.push(path.display().to_string());
        }
    }
    found
}

#[test]
fn revision_tables_have_one_writer() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../..");
    let own = manifest.join("src/revisions.rs").canonicalize().unwrap();
    let mut files = Vec::new();
    for dir in ["src", "crates", "abilities"] {
        rust_files(&root.join(dir), &mut files);
    }
    assert!(files.len() > 100, "workspace sources not found");
    let found = offenders(&files, &own);
    assert!(
        found.is_empty(),
        "revision tables or their triggers written outside revisions.rs: {found:?}"
    );
}

#[test]
fn the_guard_catches_a_write_that_skips_the_triggers() {
    let root = tempfile::tempdir().unwrap();
    let own = root.path().join("revisions.rs");
    std::fs::write(&own, "fn f() { \"UPDATE agent_epoch SET epoch=0\" }").unwrap();
    let cases = [
        "fn f() { sqlx::query(\"update agent_epoch set epoch=0\") }",
        "fn f() { sqlx::query(\"DROP TRIGGER IF EXISTS rev_agents_update\") }",
        "fn f() { sqlx::query(\"INSERT OR REPLACE INTO session_revisions VALUES(?,0,0,0)\") }",
        "fn f() { sqlx::raw_sql(\"DROP TABLE IF EXISTS agents\") }",
        "fn f() { sqlx::query(\"delete from account_instance where user_id=?\") }",
        "fn f() { sqlx::query(\"UPDATE agent_instance SET instance='x'\") }",
    ];
    for (index, case) in cases.iter().enumerate() {
        let path = root.path().join(format!("stray{index}.rs"));
        std::fs::write(&path, case).unwrap();
        let found = offenders(&[path.clone(), own.clone()], &own.canonicalize().unwrap());
        assert_eq!(found.len(), 1, "{case}");
    }
    // The one allowed use: in that file, once.
    let allowed = root.path().join("crates/modules/access/src/repository.rs");
    std::fs::create_dir_all(allowed.parent().unwrap()).unwrap();
    let rebuild = "sqlx::raw_sql(\"DROP TABLE agent_memberships;\");";
    for (code, reported) in [
        (rebuild.to_owned(), 0),
        (format!("{rebuild}{rebuild}"), 1),
        (format!("{rebuild}sqlx::query(\"DROP TABLE agents\");"), 1),
    ] {
        std::fs::write(&allowed, format!("fn f() {{ {code} }}")).unwrap();
        let found = offenders(std::slice::from_ref(&allowed), &own.canonicalize().unwrap());
        assert_eq!(found.len(), reported, "{code}");
    }
    let elsewhere = root.path().join("repository.rs");
    std::fs::write(&elsewhere, format!("fn f() {{ {rebuild} }}")).unwrap();
    assert_eq!(
        offenders(&[elsewhere], &own.canonicalize().unwrap()).len(),
        1
    );
    // Test-only code is ignored.
    let test_only = root.path().join("helper.rs");
    std::fs::write(
        &test_only,
        "#[cfg(test)]\nmod tests { fn f() { \"UPDATE agent_epoch SET epoch=0\" } }\n",
    )
    .unwrap();
    assert!(offenders(&[test_only], &own.canonicalize().unwrap()).is_empty());
}

#[tokio::test]
async fn the_session_header_moves_only_with_status_or_agent() {
    let root = tempfile::tempdir().unwrap();
    let user = pool(root.path(), "user.db").await;
    install_user(&user).await.unwrap();
    // Plain JSON stands in for sealed records; the reader is given the decoder.
    let unseal = |raw: &[u8]| Ok(serde_json::from_slice::<serde_json::Value>(raw)?);
    let write = |value: &str| {
        format!("INSERT INTO docs VALUES('session:s1',CAST('{value}' AS BLOB)) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
    };
    assert_eq!(session_header(&user, "s1", unseal).await, None);
    run(&user, &write(r#"{"status":"active","agent_id":"a"}"#)).await;
    let first = session_header(&user, "s1", unseal).await.unwrap();
    assert_eq!(first.status.as_deref(), Some("active"));
    assert_eq!(first.agent_id.as_deref(), Some("a"));
    // Stored at the current counter: a second read is answered from the header table.
    let stored: i64 =
        sqlx::query_scalar("SELECT checked FROM session_access WHERE session_id='s1'")
            .fetch_one(&user)
            .await
            .unwrap();
    assert_eq!(stored, session(&user, "s1").await.unwrap().record);
    // An activity write moves the counter but not the header.
    run(
        &user,
        &write(r#"{"status":"active","agent_id":"a","last_active_at":5}"#),
    )
    .await;
    assert_eq!(
        session_header(&user, "s1", unseal).await,
        Some(first.clone())
    );
    // Status and agent changes move it.
    run(&user, &write(r#"{"status":"archived","agent_id":"a"}"#)).await;
    assert_eq!(
        session_header(&user, "s1", unseal)
            .await
            .unwrap()
            .status
            .as_deref(),
        Some("archived")
    );
    run(&user, &write(r#"{"status":"archived","agent_id":"b"}"#)).await;
    assert_ne!(
        session_header(&user, "s1", unseal).await.unwrap().agent_id,
        first.agent_id
    );
    // An undecodable record reads as unknown.
    run(&user, "UPDATE docs SET value=x'00' WHERE key='session:s1'").await;
    assert_eq!(session_header(&user, "s1", unseal).await, None);
}

#[tokio::test]
async fn shared_participants_read_as_values() {
    let root = tempfile::tempdir().unwrap();
    let app = pool(root.path(), "app.db").await;
    assert_eq!(shared_participant(&app, "s", "u").await, Some(false));
    run(&app, "CREATE TABLE shared_participants(session_id TEXT, user_id TEXT); INSERT INTO shared_participants VALUES('s','u')").await;
    assert_eq!(shared_participant(&app, "s", "u").await, Some(true));
    assert_eq!(shared_participant(&app, "s", "other").await, Some(false));
}

/// B6: the run counter moves with every write of the run document and of its split input
/// rows, from any connection, and not for lock statements or rolled-back writes.
#[tokio::test]
async fn the_run_counter_covers_the_document_and_its_input_rows() {
    let root = tempfile::tempdir().unwrap();
    let user = pool(root.path(), "user.db").await;
    install_user(&user).await.unwrap();
    let other = pool(root.path(), "user.db").await;
    let counter = |pool: SqlitePool| async move { document_counter(&pool, "run:r").await };
    assert_eq!(counter(user.clone()).await, None);
    run(&user, "INSERT INTO docs VALUES('run:r',x'01')").await;
    let mut last = counter(user.clone()).await.unwrap();
    for sql in [
        "UPDATE docs SET value=x'02' WHERE key='run:r'",
        "INSERT INTO recovery_input VALUES('r',0,x'01')",
        "UPDATE recovery_input SET item=x'02' WHERE run_id='r'",
        "DELETE FROM recovery_input WHERE run_id='r'",
        "INSERT INTO docs VALUES('run:r',x'03') ON CONFLICT(key) DO UPDATE SET value=excluded.value",
    ] {
        run(&other, sql).await;
        let now = counter(user.clone()).await.unwrap();
        assert!(now > last, "{sql}");
        last = now;
    }
    // Lock statements and rolled-back writes move nothing; other keys move nothing.
    run(&other, "UPDATE docs SET value=value WHERE key='run:r'").await;
    run(
        &other,
        "BEGIN; UPDATE docs SET value=x'09' WHERE key='run:r'; ROLLBACK;",
    )
    .await;
    run(&other, "INSERT INTO docs VALUES('run_view:r',x'01')").await;
    assert_eq!(counter(user.clone()).await, Some(last));
    // A delete moves it too, and the row stays, so the counter never goes back.
    run(&other, "DELETE FROM docs WHERE key='run:r'").await;
    assert!(counter(user.clone()).await.unwrap() > last);
    assert_eq!(document_counter(&user, "other:r").await, None);
    assert!(document_counter(&user, "session_mode:s").await.is_none());
    run(&user, "INSERT INTO docs VALUES('session_mode:s',x'01')").await;
    assert!(document_counter(&user, "session_mode:s").await.is_some());
}

/// Every write of a run's view gives it the newest change number, in the writing transaction;
/// nothing else does.
#[tokio::test]
async fn every_run_view_write_moves_the_change_clock() {
    let root = tempfile::tempdir().unwrap();
    let user = pool(root.path(), "user.db").await;
    install_user(&user).await.unwrap();
    run(&user, "CREATE TABLE IF NOT EXISTS run_index(id TEXT PRIMARY KEY,session_id TEXT NOT NULL,status TEXT NOT NULL,updated_at INTEGER NOT NULL)").await;
    let other = pool(root.path(), "user.db").await;
    let seq = |run: &'static str| {
        let user = user.clone();
        async move {
            sqlx::query_scalar::<_, i64>("SELECT seq FROM run_changes WHERE run_id=?")
                .bind(run)
                .fetch_optional(&user)
                .await
                .unwrap()
        }
    };
    let clock = || {
        let user = user.clone();
        async move {
            let mut conn = user.acquire().await.unwrap();
            run_clock(&mut conn).await.unwrap()
        }
    };
    let (instance, start) = clock().await;
    assert_eq!(start, 0);
    assert_eq!(instance.len(), 32);
    let mut last = start;
    for sql in [
        "INSERT INTO docs VALUES('run_view:a',x'01')",
        "INSERT INTO docs VALUES('run_view:b',x'01')",
        "UPDATE docs SET value=x'02' WHERE key='run_view:a'",
        "INSERT INTO docs VALUES('run_view:a',x'03') ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        "INSERT OR REPLACE INTO docs VALUES('run_view:b',x'04')",
        "UPDATE docs SET key='run_view:c' WHERE key='run_view:b'",
    ] {
        run(&other, sql).await;
        let (same, now) = clock().await;
        assert_eq!(same, instance);
        assert!(now > last, "{sql}");
        last = now;
    }
    // The written run holds the newest number.
    assert_eq!(seq("c").await, Some(last));
    assert!(seq("a").await < Some(last));
    // Every write of a view counts, even one that stores the same bytes.
    run(&other, "UPDATE docs SET value=value WHERE key='run_view:a'").await;
    let (_, now) = clock().await;
    assert!(now > last);
    last = now;
    assert_eq!(seq("a").await, Some(last));
    // Rolled-back writes, the run record and other keys move nothing.
    for sql in [
        "BEGIN; UPDATE docs SET value=x'09' WHERE key='run_view:a'; ROLLBACK;",
        "INSERT INTO docs VALUES('run:a',x'01')",
        "INSERT INTO docs VALUES('session:a',x'01')",
    ] {
        run(&other, sql).await;
        assert_eq!(clock().await.1, last, "{sql}");
    }
    // A second install keeps the instance and the clock.
    install_user(&user).await.unwrap();
    assert_eq!(clock().await, (instance.clone(), last));
    // The window: newest first, only runs with a view, each with its last change number.
    run(&user, "INSERT INTO run_index VALUES('a','s','completed',1),('c','s','running',3),('d','s','completed',2),('e','t','completed',9)").await;
    run(&user, "INSERT INTO docs VALUES('run_view:d',x'01')").await;
    sqlx::query("DELETE FROM run_changes WHERE run_id='d'")
        .execute(&user)
        .await
        .unwrap();
    let mut conn = user.acquire().await.unwrap();
    let window = run_window(&mut conn, "s", 100).await.unwrap();
    assert_eq!(window.clock, last + 1);
    let ids: Vec<_> = window.rows.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(ids, ["c", "d", "a"]);
    assert_eq!(window.rows[1].1, None);
    assert_eq!(window.rows[0].1, seq("c").await);
    assert_eq!(run_window(&mut conn, "s", 1).await.unwrap().rows.len(), 1);
}

/// A database without the change tables (an older install) reads as unknown, never as zero.
#[tokio::test]
async fn a_missing_change_table_reads_as_unknown() {
    let root = tempfile::tempdir().unwrap();
    let user = pool(root.path(), "user.db").await;
    let mut conn = user.acquire().await.unwrap();
    assert!(run_clock(&mut conn).await.is_none());
    assert!(run_window(&mut conn, "s", 100).await.is_none());
}

/// B6: recorded document owners exist only while the document is unchanged.
#[tokio::test]
async fn document_owners_drop_with_any_write_of_the_document() {
    let root = tempfile::tempdir().unwrap();
    let user = pool(root.path(), "user.db").await;
    install_user(&user).await.unwrap();
    run(&user, "INSERT INTO docs VALUES('a',x'01'),('b',x'01')").await;
    let mut connection = user.acquire().await.unwrap();
    record_document_owners(&mut connection, "a", "{}")
        .await
        .unwrap();
    record_document_owners(&mut connection, "b", "{}")
        .await
        .unwrap();
    let owners = document_owners(&mut connection).await.unwrap();
    assert_eq!(
        owners,
        vec![
            ("a".into(), Some("{}".into())),
            ("b".into(), Some("{}".into()))
        ]
    );
    // A lock statement keeps them; a value change, a rename and a delete drop them.
    run(&user, "UPDATE docs SET value=value WHERE key='a'").await;
    assert!(document_owners(&mut connection).await.unwrap()[0]
        .1
        .is_some());
    run(&user, "UPDATE docs SET value=x'02' WHERE key='a'").await;
    assert_eq!(document_owners(&mut connection).await.unwrap()[0].1, None);
    run(&user, "UPDATE docs SET key='c' WHERE key='b'").await;
    let owners = document_owners(&mut connection).await.unwrap();
    assert!(
        owners.iter().all(|(_, owners)| owners.is_none()),
        "{owners:?}"
    );
    record_document_owners(&mut connection, "c", "{}")
        .await
        .unwrap();
    run(
        &user,
        "DELETE FROM docs WHERE key='c'; INSERT INTO docs VALUES('c',x'05')",
    )
    .await;
    assert!(document_owners(&mut connection)
        .await
        .unwrap()
        .iter()
        .all(|(_, o)| o.is_none()));
}

/// Owners read outside a write transaction are recorded only while the document still has the
/// value they came from.
#[tokio::test]
async fn owners_of_a_document_changed_since_are_not_recorded() {
    let root = tempfile::tempdir().unwrap();
    let user = pool(root.path(), "user.db").await;
    install_user(&user).await.unwrap();
    run(&user, "INSERT INTO docs VALUES('a',x'01')").await;
    let mut connection = user.acquire().await.unwrap();
    run(&user, "UPDATE docs SET value=x'02' WHERE key='a'").await;
    let old = record_unchanged_document_owners(&mut connection, "a", &[1], "{}").await;
    assert!(!old.unwrap());
    assert_eq!(document_owners(&mut connection).await.unwrap()[0].1, None);
    let current = record_unchanged_document_owners(&mut connection, "a", &[2], "{}").await;
    assert!(current.unwrap());
    run(&user, "DELETE FROM docs WHERE key='a'").await;
    let gone = record_unchanged_document_owners(&mut connection, "a", &[2], "{}").await;
    assert!(!gone.unwrap());
}

/// B6: session facts are decrypted once per record counter; a write from another
/// connection, a deletion or a missing counter reads that record again, and the time a
/// record was first seen deleted is kept.
#[tokio::test]
async fn session_facts_decrypt_only_changed_records() {
    let root = tempfile::tempdir().unwrap();
    let user = pool(root.path(), "user.db").await;
    install_user(&user).await.unwrap();
    let other = pool(root.path(), "user.db").await;
    let decrypts = std::sync::atomic::AtomicUsize::new(0);
    let unseal = |raw: &[u8]| {
        decrypts.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(serde_json::from_slice::<serde_json::Value>(raw)?)
    };
    let write = |id: &str, value: &str| {
        format!("INSERT INTO docs VALUES('session:{id}',CAST('{value}' AS BLOB)) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
    };
    run(&user, &write("a", r#"{"status":"active","agent_id":"x","created_at":5,"auto_naming":{"stage":"awaiting_message"}}"#)).await;
    run(
        &user,
        &write(
            "b",
            r#"{"status":"archived","parent_session_id":"a","main_chat":true}"#,
        ),
    )
    .await;
    run(&user, "INSERT INTO docs VALUES('session_mode:c',x'01')").await;
    let first = session_facts(&user, unseal, 1000).await.unwrap();
    assert_eq!(first.len(), 2);
    assert_eq!(first[0].id, "a");
    assert!(first[0].has(FLAG_AWAITING_MESSAGE) && !first[0].has(FLAG_CHILD));
    assert_eq!(first[1].parent_id.as_deref(), Some("a"));
    assert!(first[1].has(FLAG_CHILD) && first[1].has(FLAG_MAIN_CHAT));
    assert_eq!(decrypts.load(std::sync::atomic::Ordering::Relaxed), 2);
    assert_eq!(session_facts(&user, unseal, 1000).await.unwrap(), first);
    assert_eq!(decrypts.load(std::sync::atomic::Ordering::Relaxed), 2);
    run(&other, &write("b", r#"{"status":"deleted"}"#)).await;
    let second = session_facts(&user, unseal, 2000).await.unwrap();
    assert_eq!(decrypts.load(std::sync::atomic::Ordering::Relaxed), 3);
    assert_eq!(second[1].deleted_since, Some(2000));
    // Rewritten while deleted: the first time seen deleted is kept.
    run(&other, &write("b", r#"{"status":"deleted","title":""}"#)).await;
    let third = session_facts(&user, unseal, 3000).await.unwrap();
    assert_eq!(third[1].deleted_since, Some(2000));
    // A deleted record's own time wins over the first read.
    run(
        &other,
        &write("d", r#"{"status":"deleted","deleted_at":7}"#),
    )
    .await;
    let fourth = session_facts(&user, unseal, 4000).await.unwrap();
    assert_eq!(fourth[2].deleted_since, Some(7));
    // A missing counter row is never answered from stored facts.
    let mut connection = user.acquire().await.unwrap();
    sqlx::query("DELETE FROM session_revisions WHERE session_id='a'")
        .execute(&mut *connection)
        .await
        .unwrap();
    let before = decrypts.load(std::sync::atomic::Ordering::Relaxed);
    session_facts(&user, unseal, 5000).await.unwrap();
    assert_eq!(
        decrypts.load(std::sync::atomic::Ordering::Relaxed),
        before + 1
    );
}

#[tokio::test]
async fn platform_catalog_revision_moves_with_the_roster_and_every_credential() {
    let root = tempfile::tempdir().unwrap();
    let app = pool(root.path(), "app.db").await;
    // A database installed before the platform revision existed gains it.
    sqlx::raw_sql(
        "CREATE TABLE plain_revisions(name TEXT PRIMARY KEY, revision INTEGER NOT NULL);
        INSERT INTO plain_revisions VALUES('model_catalog',4);",
    )
    .execute(&app)
    .await
    .unwrap();
    install_app(&app).await.unwrap();
    install_app(&app).await.unwrap();
    assert_eq!(model_catalog(&app).await, Some(4));
    assert_eq!(platform_catalog(&app).await, Some(0));
    // Another process: a second pool on the same file.
    let other = pool(root.path(), "app.db").await;
    let steps: [(&str, bool); 12] = [
        ("INSERT INTO docs VALUES('platform_catalog:v1',x'01')", true),
        // The roster's lock statement changes nothing.
        ("UPDATE docs SET value=value WHERE key='platform_catalog:v1'", false),
        ("UPDATE docs SET value=x'02' WHERE key='platform_catalog:v1'", true),
        ("INSERT INTO docs VALUES('platform_catalog:v1',x'03') ON CONFLICT(key) DO UPDATE SET value=excluded.value", true),
        ("INSERT OR REPLACE INTO docs VALUES('platform_catalog:v1',x'04')", true),
        ("INSERT INTO docs VALUES('platform_credential:v1:e1',x'01')", true),
        ("UPDATE docs SET value=x'02' WHERE key='platform_credential:v1:e1'", true),
        ("UPDATE docs SET key='platform_credential:v1:e2' WHERE key='platform_credential:v1:e1'", true),
        ("DELETE FROM docs WHERE key='platform_credential:v1:e2'", true),
        ("INSERT INTO docs VALUES('platform_catalog:v2',x'01')", false),
        ("INSERT INTO docs VALUES('model_selection:catalog:v1',x'01')", false),
        ("DELETE FROM docs WHERE key='platform_catalog:v1'", true),
    ];
    let mut last = platform_catalog(&app).await.unwrap();
    for (sql, expect) in steps {
        run(&other, sql).await;
        let now = platform_catalog(&app).await.unwrap();
        assert_eq!(now != last, expect, "{sql}");
        last = now;
    }
    // The model catalog moved only with its own document.
    assert_eq!(model_catalog(&app).await, Some(5));
    // A write rolled back moves nothing.
    let mut tx = other.begin().await.unwrap();
    sqlx::query("INSERT INTO docs VALUES('platform_catalog:v1',x'09')")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(platform_catalog(&app).await, Some(last));
}

#[tokio::test]
async fn agent_instance_differs_for_a_re_created_database() {
    let root = tempfile::tempdir().unwrap();
    let first = agent_pool(root.path(), "agent.db").await;
    install_agent(&first).await.unwrap();
    let before = agent_revision(&first).await.unwrap();
    assert_eq!(before.instance.len(), 32);
    // An installation of the instance on an older database keeps its epoch.
    run(
        &first,
        "INSERT INTO agents VALUES('a','A','','p','m','active',x'01',1,0,0)",
    )
    .await;
    let moved = agent_revision(&first).await.unwrap();
    assert_eq!(moved.instance, before.instance);
    assert_eq!(moved.epoch, before.epoch + 1);
    install_agent(&first).await.unwrap();
    assert_eq!(agent_revision(&first).await.unwrap(), moved);
    first.close().await;
    // The agent is removed with its database and re-created with the same id: the epoch
    // starts again, the instance does not repeat.
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(root.path().join(format!("agent.db{suffix}")));
    }
    let again = agent_pool(root.path(), "agent.db").await;
    install_agent(&again).await.unwrap();
    run(
        &again,
        "INSERT INTO agents VALUES('a','A','','p','m','active',x'01',1,0,0)",
    )
    .await;
    let now = agent_revision(&again).await.unwrap();
    assert_eq!(now.epoch, moved.epoch);
    assert_ne!(now, moved);
    // A database with the epoch but no instance (installed by an older build) reads as
    // unknown until it is installed again.
    let old = agent_pool(root.path(), "old.db").await;
    run(&old, "CREATE TABLE agent_epoch(singleton INTEGER PRIMARY KEY CHECK(singleton=1), epoch INTEGER NOT NULL);
        INSERT INTO agent_epoch VALUES(1,9);").await;
    assert_eq!(agent_revision(&old).await, None);
    install_agent(&old).await.unwrap();
    assert_eq!(agent_revision(&old).await.unwrap().epoch, 9);
}

async fn caller_principals(app: &SqlitePool) -> Principals {
    principals(app, app, "caller", "a").await.unwrap()
}

#[tokio::test]
async fn account_instance_never_repeats_for_a_re_created_account() {
    let root = tempfile::tempdir().unwrap();
    let app = pool(root.path(), "app.db").await;
    run(
        &app,
        "CREATE TABLE agent_directory(id TEXT PRIMARY KEY, owner_id TEXT NOT NULL);
        CREATE TABLE user_accounts(user_id TEXT PRIMARY KEY, username TEXT, value BLOB,
            auth_epoch INTEGER NOT NULL DEFAULT 0);
        INSERT INTO agent_directory VALUES('a','owner');
        INSERT INTO user_accounts VALUES('owner','owner',x'01',0);
        INSERT INTO user_accounts VALUES('caller','caller',x'01',0);",
    )
    .await;
    // Existing accounts are seeded once.
    install_accounts(&app).await.unwrap();
    install_accounts(&app).await.unwrap();
    let other = pool(root.path(), "app.db").await;
    let start = caller_principals(&app).await;
    // Ordinary row writes keep the instance (the epoch is the account writer's business).
    run(
        &other,
        "UPDATE user_accounts SET value=x'02',auth_epoch=auth_epoch+1 WHERE user_id='caller'",
    )
    .await;
    let updated = caller_principals(&app).await;
    assert_eq!(updated.caller_instance, start.caller_instance);
    assert_eq!(updated.caller_epoch, 1);
    // Deleted and re-created with the same id from another handle: the epoch starts again
    // at the old value, the instance is new, so the pair never matches the old one.
    run(&other, "DELETE FROM user_accounts WHERE user_id='caller'").await;
    assert_eq!(principals(&app, &app, "caller", "a").await, None);
    run(
        &other,
        "INSERT INTO user_accounts VALUES('caller','caller',x'01',1)",
    )
    .await;
    let again = caller_principals(&app).await;
    assert_eq!(again.caller_epoch, updated.caller_epoch);
    assert!(again.caller_instance > updated.caller_instance);
    assert_ne!(again, updated);
    // The highest instance deleted is not handed out again (AUTOINCREMENT).
    run(&other, "DELETE FROM user_accounts WHERE user_id='caller'").await;
    run(
        &other,
        "INSERT OR IGNORE INTO user_accounts VALUES('caller','caller',x'01',1)",
    )
    .await;
    assert!(caller_principals(&app).await.caller_instance > again.caller_instance);
    // An ignored insert of an existing account changes nothing.
    let now = caller_principals(&app).await;
    run(
        &other,
        "INSERT OR IGNORE INTO user_accounts VALUES('caller','caller',x'03',0)",
    )
    .await;
    assert_eq!(caller_principals(&app).await, now);
    // A changed id moves the instance of both ids.
    run(
        &other,
        "UPDATE user_accounts SET user_id='owner2' WHERE user_id='owner'",
    )
    .await;
    assert_eq!(principals(&app, &app, "caller", "a").await, None);
    run(
        &other,
        "UPDATE user_accounts SET user_id='owner' WHERE user_id='owner2'",
    )
    .await;
    assert!(caller_principals(&app).await.owner_instance > now.owner_instance);
}

/// A one-connection pool on `root/name` whose statements are counted (statement reduction S2).
async fn counted_pool(
    root: &Path,
    name: &str,
) -> (SqlitePool, &'static std::sync::atomic::AtomicU64) {
    let counter = crate::statement_trace::counter();
    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(root.join(name))
        .create_if_missing(true)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        .busy_timeout(std::time::Duration::from_secs(5));
    let pool = crate::statement_trace::counted_pool(options, counter)
        .await
        .unwrap();
    (pool, counter)
}

fn taken(counter: &std::sync::atomic::AtomicU64) -> u64 {
    counter.swap(0, std::sync::atomic::Ordering::Relaxed)
}

/// The owner's model database, here the same file as everything else.
fn owner(pool: &SqlitePool) -> impl FnOnce(String) -> std::future::Ready<Option<SqlitePool>> {
    let pool = pool.clone();
    move |_| std::future::ready(Some(pool))
}

async fn separate_application_parts(
    app: &SqlitePool,
    caller: &str,
    agent: &str,
    sid: &str,
) -> ApplicationParts {
    ApplicationParts {
        principals: principals(app, app, caller, agent).await,
        participant: shared_participant(app, sid, caller).await,
        model_catalog: match agent_owner(app, agent).await {
            Some(_) => model_catalog(app).await,
            None => None,
        },
        platform: platform_catalog(app).await,
    }
}

#[tokio::test]
async fn the_application_parts_equal_the_separate_reads_in_one_statement() {
    let root = tempfile::tempdir().unwrap();
    let app = pool(root.path(), "app.db").await;
    let cases = [
        ("caller", "a", "s"),
        ("caller", "a", "other"),
        ("nobody", "a", "s"),
        ("caller", "missing", "s"),
        ("owner", "a", "s"),
    ];
    // No tables yet: the one statement fails and every part is read on its own, as before.
    for (caller, agent, sid) in cases {
        assert_eq!(
            application_parts(&app, &app, &app, owner(&app), caller, agent, sid).await,
            separate_application_parts(&app, caller, agent, sid).await
        );
    }
    run(&app, "CREATE TABLE agent_directory(id TEXT PRIMARY KEY, owner_id TEXT NOT NULL);
        CREATE TABLE user_accounts(user_id TEXT PRIMARY KEY, auth_epoch INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE shared_participants(session_id TEXT, user_id TEXT);
        INSERT INTO agent_directory VALUES('a','owner'); INSERT INTO user_accounts VALUES('caller',3);
        INSERT INTO shared_participants VALUES('s','caller');").await;
    install_app(&app).await.unwrap();
    // Owner account missing, then instances installed, then complete.
    for (caller, agent, sid) in cases {
        assert_eq!(
            application_parts(&app, &app, &app, owner(&app), caller, agent, sid).await,
            separate_application_parts(&app, caller, agent, sid).await
        );
    }
    install_accounts(&app).await.unwrap();
    run(&app, "INSERT INTO user_accounts VALUES('owner',7)").await;
    for (caller, agent, sid) in cases {
        assert_eq!(
            application_parts(&app, &app, &app, owner(&app), caller, agent, sid).await,
            separate_application_parts(&app, caller, agent, sid).await
        );
    }
    let complete = application_parts(&app, &app, &app, owner(&app), "caller", "a", "s").await;
    assert!(complete.principals.is_some());
    assert_eq!(complete.participant, Some(true));
    assert!(complete.model_catalog.is_some() && complete.platform.is_some());
    // One statement per database (app.db, the accounts, the agent owner's models.db, the Model
    // Catalog's models.db; here one file) where the separate reads take six.
    let (counted, counter) = counted_pool(root.path(), "app.db").await;
    taken(counter);
    assert_eq!(
        application_parts(
            &counted,
            &counted,
            &counted,
            owner(&counted),
            "caller",
            "a",
            "s"
        )
        .await,
        complete
    );
    assert_eq!(taken(counter), 4);
    separate_application_parts(&counted, "caller", "a", "s").await;
    assert_eq!(taken(counter), 6);
}

/// With the accounts in a file of their own, the answer is complete, moves with either account
/// and is unknown (read as changed) when that file cannot be read.
#[tokio::test]
async fn the_principals_come_from_two_files() {
    let root = tempfile::tempdir().unwrap();
    let app = pool(root.path(), "app.db").await;
    let accounts = pool(root.path(), "accounts.db").await;
    run(
        &app,
        "CREATE TABLE agent_directory(id TEXT PRIMARY KEY, owner_id TEXT NOT NULL);
        CREATE TABLE shared_participants(session_id TEXT, user_id TEXT);
        INSERT INTO agent_directory VALUES('a','owner');",
    )
    .await;
    install_app(&app).await.unwrap();
    run(&accounts, "CREATE TABLE user_accounts(user_id TEXT PRIMARY KEY, auth_epoch INTEGER NOT NULL DEFAULT 0);
        INSERT INTO user_accounts VALUES('caller',3); INSERT INTO user_accounts VALUES('owner',7);").await;
    install_accounts(&accounts).await.unwrap();
    let read = || async {
        application_parts(&app, &accounts, &app, owner(&app), "caller", "a", "s").await
    };
    let before = read().await;
    assert_eq!(before.participant, Some(false));
    assert!(before.principals.is_some());
    assert_eq!(read().await, before);
    let mut last = before.principals;
    for change in [
        "UPDATE user_accounts SET auth_epoch=8 WHERE user_id='owner'",
        "UPDATE user_accounts SET auth_epoch=4 WHERE user_id='caller'",
        "DELETE FROM user_accounts WHERE user_id='caller'; INSERT INTO user_accounts VALUES('caller',4)",
    ] {
        run(&accounts, change).await;
        let now = read().await.principals;
        assert!(now.is_some() && now != last, "{change}");
        last = now;
    }
    run(
        &accounts,
        "ALTER TABLE user_accounts RENAME TO out_of_reach",
    )
    .await;
    let unknown = read().await;
    assert_eq!(unknown.principals, None);
    assert_eq!(unknown.participant, Some(false));
}

#[tokio::test]
async fn the_session_parts_equal_the_separate_reads_and_a_checked_header_costs_one_statement() {
    let root = tempfile::tempdir().unwrap();
    let user = pool(root.path(), "user.db").await;
    install_user(&user).await.unwrap();
    let unseal = |raw: &[u8]| Ok(serde_json::from_slice::<serde_json::Value>(raw)?);
    let write = |value: &str| {
        format!("INSERT INTO docs VALUES('session:s1',CAST('{value}' AS BLOB)) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
    };
    let (counted, counter) = counted_pool(root.path(), "user.db").await;
    let check = |pool: SqlitePool| async move {
        let together = session_parts(&pool, "s1", unseal).await;
        let separate = (
            session(&pool, "s1").await,
            session_header(&pool, "s1", unseal).await,
        );
        assert_eq!(together, separate);
        together
    };
    assert_eq!(check(counted.clone()).await, (None, None));
    run(&user, &write(r#"{"status":"active","agent_id":"a"}"#)).await;
    // Not yet checked at this counter: read and stored as `session_header` does.
    let first = check(counted.clone()).await;
    assert_eq!(first.1.as_ref().unwrap().status.as_deref(), Some("active"));
    // Checked at the current counter: one statement where the separate reads take five.
    taken(counter);
    assert_eq!(session_parts(&counted, "s1", unseal).await, first);
    assert_eq!(taken(counter), 1);
    session(&counted, "s1").await;
    session_header(&counted, "s1", unseal).await;
    assert_eq!(taken(counter), 5);
    // An activity write moves the counter, not the header; status and agent do.
    run(
        &user,
        &write(r#"{"status":"active","agent_id":"a","last_active_at":5}"#),
    )
    .await;
    assert_eq!(check(counted.clone()).await.1, first.1);
    run(&user, &write(r#"{"status":"archived","agent_id":"b"}"#)).await;
    let changed = check(counted.clone()).await;
    assert_eq!(
        changed.1.as_ref().unwrap().status.as_deref(),
        Some("archived")
    );
    assert_ne!(changed.1, first.1);
    // An undecodable record reads as unknown either way.
    run(&user, "UPDATE docs SET value=x'00' WHERE key='session:s1'").await;
    assert_eq!(check(counted.clone()).await.1, None);
}

#[tokio::test]
async fn a_counted_document_and_its_counter_come_from_one_statement() {
    let root = tempfile::tempdir().unwrap();
    let user = pool(root.path(), "user.db").await;
    install_user(&user).await.unwrap();
    assert!(document_with_counter(&user, "other:s1").await.is_err());
    assert_eq!(
        document_with_counter(&user, "session_ability_state:s1")
            .await
            .unwrap(),
        (None, None)
    );
    run(
        &user,
        "INSERT INTO docs VALUES('session_ability_state:s1',x'01')",
    )
    .await;
    let counter = document_counter(&user, "session_ability_state:s1").await;
    assert!(counter.is_some());
    assert_eq!(
        document_with_counter(&user, "session_ability_state:s1")
            .await
            .unwrap(),
        (counter, Some(vec![1]))
    );
}
