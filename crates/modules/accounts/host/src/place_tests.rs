//! The move into the accounts' own file and the way back, on made-up accounts, with a stop at
//! every step.
#![allow(clippy::unwrap_used)]
use super::place::{self, copy_back, find, move_out, Accounts, Step};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::path::{Path, PathBuf};
use webagent_accounts::account_database::{
    events_that_stay, has_moved, marker, unreadable, Marker, EVENT_KINDS,
};
use webagent_accounts::{RecordCodec, Repository};
use webagent_storage::codec::Codec;
use webagent_storage::pool::{close_pool, open_pool, APP_ACCOUNTS_DATABASE};

/// Seals as a program does that found the accounts at `accounts`.
struct Keys<'a>(&'a Codec, &'a Accounts);
impl RecordCodec for Keys<'_> {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        match &self.1.place.cipher {
            Some(cipher) => cipher.seal(value),
            None => self.0.seal(value),
        }
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        match &self.1.place.cipher {
            Some(cipher) => cipher.unseal(value),
            None => self.0.unseal(value),
        }
    }
    fn seal_app(&self, value: &Value) -> Result<Vec<u8>> {
        self.0.seal(value)
    }
    fn unseal_app(&self, value: &[u8]) -> Result<Value> {
        self.0.unseal(value)
    }
}

struct Fixture {
    root: tempfile::TempDir,
    app: SqlitePool,
    codec: Codec,
}
impl Fixture {
    /// The application database with one of every kind of account record.
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let app = open_pool(&root.path().join("db/app.db"), true, false)
            .await
            .unwrap();
        let codec = Codec::new(&[7; 32]).unwrap();
        let f = Self { root, app, codec };
        let accounts = f.find(false).await.unwrap();
        f.set_up(&accounts).await;
        let repo = f.repo(&accounts);
        repo.create_user_account(
            "first-person",
            "long-fixture-password-hash",
            webagent_access::initial_user_access(),
        )
        .await
        .unwrap();
        repo.create_guest_account(webagent_access::initial_guest_access())
            .await
            .unwrap();
        // A number that was given and is gone, so the next one is not the row count.
        sqlx::raw_sql(
            "INSERT INTO account_instance(user_id) VALUES('gone');
            DELETE FROM account_instance WHERE user_id='gone';
            UPDATE tier_change_counter SET newest=41;
            INSERT INTO tier_changes VALUES(41,'someone','pro','admin',NULL,5,6);
            INSERT INTO account_tiers(user_id,tier_id,admin_tier) VALUES('someone','pro','pro');
            INSERT INTO auth_ceremonies VALUES(x'01','passkey_login',NULL,NULL,NULL,1,2,NULL);
            INSERT INTO password_reset_requests(lookup,created_at) VALUES(x'02',3);
            INSERT INTO account_tokens(token_hash,user_id,purpose,to_lookup,created_at,expires_at,value)
                VALUES(x'07','someone','wrong_try',x'08',1,9999999999,x''),
                    (x'09','someone','recheck_paused',x'08',1,9999999999,x'');",
        )
        .execute(&f.app)
        .await
        .unwrap();
        for sql in [
            "INSERT INTO docs(key,value) VALUES('auth:' || printf('%064x',31),?)",
            "INSERT INTO docs(key,value) VALUES('admin',?)",
            "INSERT INTO docs(key,value) VALUES('auth:registration_policy',?)",
            "INSERT INTO account_factors(user_id,value) VALUES('someone',?)",
            "INSERT INTO account_tokens(token_hash,user_id,purpose,created_at,expires_at,value)
                VALUES(x'03','someone','reauth',1,2,?)",
            "INSERT INTO account_passkeys(credential_id,user_id,user_handle,created_at,value)
                VALUES(x'04','someone',x'05',1,?)",
            "INSERT INTO guest_details(entry,at,value) VALUES(9,1,?)",
            "INSERT INTO events(session_id,kind,payload) VALUES('','agent_status_changed',?)",
            "INSERT INTO mail_stage(stage,user_id,kind,to_lookup,created_at,expires_at,status,content)
                VALUES('mail-one','someone','password_reset',x'06',1,9999999999,'queued',?)",
        ] {
            sqlx::query(sql)
                .bind(f.codec.seal(&json!({"said": sql})).unwrap())
                .execute(&f.app)
                .await
                .unwrap();
        }
        f
    }
    fn path(&self) -> PathBuf {
        self.root.path().join(APP_ACCOUNTS_DATABASE)
    }
    async fn find(&self, move_now: bool) -> Result<Accounts> {
        let lock = place::starting(self.root.path()).await?;
        find(self.root.path(), &self.app, &self.codec, lock, move_now).await
    }
    fn repo<'a>(&'a self, accounts: &'a Accounts) -> Repository<'a, Keys<'a>> {
        Repository::new(&accounts.pool, &self.app, Keys(&self.codec, accounts))
    }
    /// What the ordinary start does with the accounts' tables.
    async fn set_up(&self, accounts: &Accounts) {
        self.repo(accounts).initialize().await.unwrap();
        webagent_storage::revisions::install_accounts(&accounts.pool)
            .await
            .unwrap();
        webagent_accounts::ensure_tier_tables(&accounts.pool, 0, false)
            .await
            .unwrap();
        self.repo(accounts).repair_index().await.unwrap();
    }
    /// A start that moves the accounts, stopped at `stop`.
    async fn move_until(&self, stop: Option<Step>) -> Result<Accounts> {
        let accounts = self.find(true).await?;
        let Some(lock) = accounts.to_move else {
            return Ok(accounts);
        };
        let at = |step| {
            if Some(step) == stop {
                bail!("stopped at {step:?}");
            }
            Ok(())
        };
        let moved = move_out(self.root.path(), &self.app, &self.codec, lock, &at).await?;
        self.set_up(&moved).await;
        Ok(moved)
    }
    async fn back(&self, stop: Option<Step>) -> Result<Option<Value>> {
        let at = |step| {
            if Some(step) == stop {
                bail!("stopped at {step:?}");
            }
            Ok(())
        };
        copy_back(self.root.path(), &self.app, &self.codec, 100, &at).await
    }
    /// Files beside the accounts' own one, by what follows its name.
    fn beside(&self, what: &str) -> usize {
        let folder = self.path();
        let Ok(entries) = std::fs::read_dir(folder.parent().unwrap()) else {
            return 0;
        };
        entries
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name();
                name.to_string_lossy()
                    .starts_with(&format!("app_accounts.db.{what}"))
            })
            .count()
    }
}

/// Every account record of `accounts` as text, opened.
async fn content(f: &Fixture, accounts: &Accounts) -> Vec<String> {
    let mut all = Vec::new();
    for (table, sealed, rows) in [
        ("user_accounts", "value", "1"),
        ("user_profiles", "value", "1"),
        ("account_tokens", "value", "1"),
        ("account_factors", "value", "1"),
        ("account_passkeys", "value", "1"),
        ("guest_details", "value", "1"),
        (
            "docs",
            "value",
            "key='admin' OR (key GLOB 'auth:*' AND length(key)=69)",
        ),
        ("events", "payload", "kind='account_created'"),
    ] {
        let found: Vec<Vec<u8>> = sqlx::query_scalar(&format!(
            "SELECT {sealed} FROM {table} WHERE {rows} ORDER BY rowid"
        ))
        .fetch_all(&accounts.pool)
        .await
        .unwrap();
        assert!(!found.is_empty(), "{table}");
        for value in found {
            if table == "account_tokens" && value.is_empty() {
                continue;
            }
            let opened = Keys(&f.codec, accounts).unseal(&value).unwrap();
            all.push(format!("{table} {opened}"));
        }
    }
    let instances: Vec<(i64, String)> =
        sqlx::query_as("SELECT instance,user_id FROM account_instance ORDER BY instance")
            .fetch_all(&accounts.pool)
            .await
            .unwrap();
    let newest: i64 = sqlx::query_scalar("SELECT newest FROM tier_change_counter")
        .fetch_one(&accounts.pool)
        .await
        .unwrap();
    all.push(format!("{instances:?} {newest}"));
    // Wrong tries at a re-check only count: their value is empty.
    let tries: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT purpose,hex(token_hash)||hex(to_lookup),expires_at FROM account_tokens
        WHERE typeof(value)='blob' AND length(value)=0 ORDER BY token_hash",
    )
    .fetch_all(&accounts.pool)
    .await
    .unwrap();
    assert!(tries.len() >= 2, "{tries:?}");
    all.push(format!("{tries:?}"));
    all
}

/// The end of a program that used moved accounts.
async fn closed(accounts: Accounts) {
    close_pool(&accounts.pool).await;
}

async fn count(pool: &SqlitePool, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

#[tokio::test]
async fn the_move_keeps_every_record_and_the_old_rows_can_only_go() {
    let f = Fixture::new().await;
    let before = f.find(false).await.unwrap();
    let expected = content(&f, &before).await;
    drop(before);
    let moved = f.move_until(None).await.unwrap();
    assert_eq!(content(&f, &moved).await, expected);
    let mode: String = sqlx::query_scalar("PRAGMA journal_mode")
        .fetch_one(&moved.pool)
        .await
        .unwrap();
    let synchronous = count(&moved.pool, "PRAGMA synchronous").await;
    assert_eq!((mode.as_str(), synchronous), ("wal", 2), "as app.db");
    let raw: Vec<u8> = sqlx::query_scalar("SELECT value FROM user_accounts LIMIT 1")
        .fetch_one(&moved.pool)
        .await
        .unwrap();
    assert!(f.codec.unseal(&raw).is_err(), "sealed with its own key");
    // The next number is the one app.db would have given.
    let next = "SELECT max(seq) FROM sqlite_sequence WHERE name='account_instance'";
    assert_eq!(count(&moved.pool, next).await, count(&f.app, next).await);
    // Other records did not go along.
    let other = "SELECT COUNT(*) FROM docs WHERE key='auth:registration_policy'";
    assert_eq!(count(&moved.pool, other).await, 0);
    assert_eq!(count(&f.app, other).await, 1);
    let agents = "SELECT COUNT(*) FROM events WHERE kind='agent_status_changed'";
    assert_eq!(count(&moved.pool, agents).await, 0);

    #[cfg(unix)]
    {
        use webagent_platform::fs::PermissionsExt;
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&f.path()), 0o600);
        assert_eq!(mode(f.path().parent().unwrap()), 0o700);
    }

    for refused in [
        "INSERT INTO user_accounts(user_id,username,value) VALUES('late','late',x'00')",
        "UPDATE user_accounts SET auth_epoch=auth_epoch+1",
        "INSERT INTO docs(key,value) VALUES('auth:late',x'00')",
        "UPDATE docs SET value=x'00' WHERE key='admin'",
        "INSERT INTO events(session_id,kind,payload) VALUES('','guest_chats_expired',x'00')",
        "UPDATE events SET payload=x'00' WHERE kind='account_created'",
        "INSERT OR REPLACE INTO account_factors(user_id,value) VALUES('someone',x'00')",
    ] {
        assert!(
            sqlx::query(refused).execute(&f.app).await.is_err(),
            "{refused}"
        );
    }
    sqlx::query("INSERT INTO docs(key,value) VALUES('something_else',x'00')")
        .execute(&f.app)
        .await
        .unwrap();

    // Events of others, and of chats, are written there as before.
    for kind in ["agent_status_changed", "account_created"] {
        sqlx::query("INSERT INTO events(session_id,kind,payload) VALUES(?,?,x'00')")
            .bind(if kind == "account_created" {
                "a-chat"
            } else {
                ""
            })
            .bind(kind)
            .execute(&f.app)
            .await
            .unwrap();
    }
    // No old sign-in is left that could count again.
    let old = "SELECT COUNT(*) FROM docs WHERE key GLOB 'auth:*' AND length(key)=69";
    assert_eq!(
        (count(&f.app, old).await, count(&moved.pool, old).await),
        (0, 1)
    );

    // A deleted account leaves neither its old rows nor its place in the index.
    let repo = f.repo(&moved);
    let guest: String =
        sqlx::query_scalar("SELECT user_id FROM user_accounts WHERE username=user_id LIMIT 1")
            .fetch_one(&moved.pool)
            .await
            .unwrap();
    repo.delete_guest(&guest, &json!({})).await.unwrap();
    for table in [
        "user_accounts",
        "user_profiles",
        "account_index",
        "account_instance",
    ] {
        let left: i64 =
            sqlx::query_scalar(&format!("SELECT COUNT(*) FROM {table} WHERE user_id=?"))
                .bind(&guest)
                .fetch_one(&f.app)
                .await
                .unwrap();
        assert_eq!(left, 0, "{table}");
    }
    // A new one is written only in the file, and indexed.
    let made = repo
        .create_guest_account(webagent_access::initial_guest_access())
        .await
        .unwrap();
    let id = made["user_id"].as_str().unwrap();
    let indexed: Option<String> =
        sqlx::query_scalar("SELECT accounts_id FROM account_index WHERE user_id=?")
            .bind(id)
            .fetch_optional(&f.app)
            .await
            .unwrap();
    assert_eq!(indexed.as_deref(), Some("app_accounts"));
}

#[tokio::test]
async fn a_move_stopped_anywhere_is_finished_by_the_next_start() {
    for step in [Step::Copied, Step::Compared, Step::Renamed, Step::Committed] {
        let f = Fixture::new().await;
        let before = f.find(false).await.unwrap();
        let expected = content(&f, &before).await;
        drop(before);
        assert!(f.move_until(Some(step)).await.is_err(), "{step:?}");
        let decided = matches!(marker(&f.app).await.unwrap(), Marker::OwnFile(_));
        assert_eq!(decided, step == Step::Committed, "{step:?}");
        if !decided {
            // A start that does not move them goes on with app.db.
            let here = f.find(false).await.unwrap();
            assert!(here.place.cipher.is_none(), "{step:?}");
            assert_eq!(content(&f, &here).await, expected, "{step:?}");
            assert_eq!(
                f.beside("aside"),
                0,
                "{step:?}: left alone until the next move"
            );
        }
        let moved = f.move_until(None).await.unwrap();
        assert!(moved.place.cipher.is_some(), "{step:?}");
        assert_eq!(content(&f, &moved).await, expected, "{step:?}");
        assert_eq!(f.beside("moving"), 0, "{step:?}");
        // A finished file that never counted is kept under another name.
        let aside = usize::from(step == Step::Renamed);
        assert_eq!(f.beside("aside"), aside, "{step:?}");
        assert_eq!(place::files_set_aside(f.root.path()).unwrap(), aside);
        closed(moved).await;
        let again = f.find(true).await.unwrap();
        assert!(again.to_move.is_none(), "moved once");
    }
}

#[tokio::test]
async fn a_record_that_cannot_be_opened_stops_the_move_and_nothing_changes() {
    let f = Fixture::new().await;
    sqlx::query("INSERT INTO docs(key,value) VALUES('auth:' || printf('%064x',32),x'0102')")
        .execute(&f.app)
        .await
        .unwrap();
    let error = f.move_until(None).await.err().unwrap();
    assert!(
        format!("{error:#}").contains("A record in docs"),
        "{error:#}"
    );
    assert_eq!(marker(&f.app).await.unwrap(), Marker::None);
    assert!(!f.path().exists());
    assert!(f.find(false).await.is_ok());
}

#[tokio::test]
async fn the_way_back_keeps_what_happened_since_the_move() {
    for stop in [None, Some(Step::BackCopied), Some(Step::BackCommitted)] {
        let f = Fixture::new().await;
        let moved = f.move_until(None).await.unwrap();
        // Both files count events on; the same number then names two different ones.
        f.repo(&moved)
            .create_user_account(
                "after-the-move",
                "another-fixture-password-hash",
                webagent_access::initial_user_access(),
            )
            .await
            .unwrap();
        for kind in EVENT_KINDS {
            let repo = f.repo(&moved);
            repo.audit_guest_retention(kind, &json!({"after": kind}))
                .await
                .unwrap();
        }
        sqlx::query(
            "INSERT INTO events(session_id,kind,payload) VALUES('','agent_status_changed',?)",
        )
        .bind(f.codec.seal(&json!({"after": true})).unwrap())
        .execute(&f.app)
        .await
        .unwrap();
        let expected = content(&f, &moved).await;
        // A program that still runs is not left behind.
        assert!(f.back(None).await.is_err());
        closed(moved).await;

        if stop.is_some() {
            let stopped = format!("{:#}", f.back(stop).await.err().unwrap());
            assert!(stopped.contains("stopped at"), "{stopped}");
        }
        if stop == Some(Step::BackCopied) {
            // Nothing was decided: a start goes on with the file.
            let here = f.find(false).await.unwrap();
            assert!(here.place.cipher.is_some());
            assert_eq!(content(&f, &here).await, expected);
        }
        f.back(None).await.unwrap();
        assert!(f.back(None).await.unwrap().is_none(), "back once");
        let back = f.find(false).await.unwrap();
        assert!(back.place.cipher.is_none());
        assert_eq!(content(&f, &back).await, expected);
        assert_eq!(f.beside("aside"), 1);
        assert!(!f.path().exists());
        let agents = "SELECT COUNT(*) FROM events WHERE kind='agent_status_changed'";
        assert_eq!(count(&f.app, agents).await, 2);
        for kind in EVENT_KINDS {
            let sealed: Vec<u8> =
                sqlx::query_scalar("SELECT payload FROM events WHERE kind=? ORDER BY seq DESC")
                    .bind(kind)
                    .fetch_one(&f.app)
                    .await
                    .unwrap();
            assert_eq!(f.codec.unseal(&sealed).unwrap()["after"], *kind);
        }
        // The waiting mail was handed over and opens with the installation's key.
        let mail: Vec<u8> = sqlx::query_scalar("SELECT content FROM mail_outbox")
            .fetch_one(&f.app)
            .await
            .unwrap();
        assert!(f.codec.unseal(&mail).is_ok());
        // The old rows are ordinary ones again, and their own triggers are back.
        f.set_up(&back).await;
        let made = f
            .repo(&back)
            .create_guest_account(webagent_access::initial_guest_access())
            .await
            .unwrap();
        let instance: i64 =
            sqlx::query_scalar("SELECT instance FROM account_instance WHERE user_id=?")
                .bind(made["user_id"].as_str().unwrap())
                .fetch_one(&f.app)
                .await
                .unwrap();
        assert!(instance > 4, "a number is never given twice: {instance}");
        // And they can move again, into a new file.
        drop(back);
        assert!(f.move_until(None).await.unwrap().place.cipher.is_some());
    }
}

#[tokio::test]
async fn unknown_records_stop_the_way_back_before_any_change() {
    let f = Fixture::new().await;
    let stays = [("agent_status_changed".to_owned(), 1)];
    let mut app = f.app.acquire().await.unwrap();
    assert_eq!(events_that_stay(&mut app).await.unwrap(), stays);
    drop(app);
    let moved = f.move_until(None).await.unwrap();
    let written = f
        .repo(&moved)
        .audit_guest_retention("new_kind", &json!({}))
        .await;
    assert!(written.is_err(), "the writer refuses it");
    // SQLite's own tables are no reason to stop.
    sqlx::query("ANALYZE").execute(&moved.pool).await.unwrap();
    let expected = content(&f, &moved).await;
    closed(moved).await;
    let check = |found: Value| found["unknown_records"].clone();
    let old_rows = "SELECT COUNT(*) FROM user_accounts";
    let mail = "SELECT COUNT(*) FROM mail_outbox";
    let before = (count(&f.app, old_rows).await, count(&f.app, mail).await);
    for (add, told, remove) in [
        (
            "INSERT INTO events(session_id,kind,payload) VALUES('','new_kind',x'00')",
            "event new_kind (1)",
            "DELETE FROM events WHERE kind='new_kind'",
        ),
        (
            "INSERT INTO docs(key,value) VALUES('new_rule:X1',x'00')",
            "1 records in docs like aaa_aaaa:a9",
            "DELETE FROM docs WHERE key='new_rule:X1'",
        ),
        (
            "CREATE TABLE new_table(id INTEGER PRIMARY KEY)",
            "table new_table",
            "DROP TABLE new_table",
        ),
    ] {
        let here = f.find(false).await.unwrap();
        sqlx::query(add).execute(&here.pool).await.unwrap();
        closed(here).await;
        let error = format!("{:#}", f.back(None).await.err().unwrap());
        assert!(error.contains(told), "{error}");
        assert!(error.contains("Go back with the newest version"), "{error}");
        assert!(!error.contains("new_rule"), "{error}");
        let found = check(place::run_check(f.root.path()).await.unwrap());
        assert_eq!(found, json!([told]));
        // The file still decides, and neither side changed; the mail was not handed over.
        let here = f.find(false).await.unwrap();
        assert!(here.place.cipher.is_some());
        sqlx::query(remove).execute(&here.pool).await.unwrap();
        assert_eq!(content(&f, &here).await, expected);
        let after = (count(&f.app, old_rows).await, count(&f.app, mail).await);
        assert_eq!(after, before);
        closed(here).await;
    }
    let found = check(place::run_check(f.root.path()).await.unwrap());
    assert_eq!(found, json!([]));
    // Another file than the one in use gets no reassuring answer.
    for (id, right) in [("file_id||'x'", false), ("rtrim(file_id,'x')", true)] {
        let file = SqlitePool::connect(&format!("sqlite://{}", f.path().display()))
            .await
            .unwrap();
        sqlx::query(&format!("UPDATE accounts_file SET file_id={id}"))
            .execute(&file)
            .await
            .unwrap();
        file.close().await;
        assert_eq!(place::run_check(f.root.path()).await.is_ok(), right);
    }
    f.back(None).await.unwrap();
}

/// The files that hold what is not yet in the accounts' file.
fn companions(f: &Fixture) -> Vec<PathBuf> {
    ["-wal", "-shm", "-journal"]
        .into_iter()
        .map(|end| {
            let mut name = f.path().into_os_string();
            name.push(end);
            PathBuf::from(name)
        })
        .filter(|path| path.exists())
        .collect()
}

/// The accounts in the one file that was set aside, read from it alone.
async fn people_set_aside(f: &Fixture) -> i64 {
    assert_eq!(f.beside("aside"), 1, "one file, with nothing beside it");
    let folder = f.path().parent().unwrap().to_owned();
    let aside = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| path.to_string_lossy().contains(".aside-"))
        .unwrap();
    let pool = SqlitePool::connect(&format!("sqlite://{}", aside.display()))
        .await
        .unwrap();
    let people = count(&pool, "SELECT COUNT(*) FROM user_accounts").await;
    pool.close().await;
    people
}

async fn one_more_account(f: &Fixture, accounts: &Accounts) {
    f.repo(accounts)
        .create_user_account(
            "the-last-change",
            "another-fixture-password-hash",
            webagent_access::initial_user_access(),
        )
        .await
        .unwrap();
}

/// A program gives up its share of the accounts before its connections are closed.
#[tokio::test]
async fn the_way_back_waits_until_every_connection_is_closed() {
    let f = Fixture::new().await;
    let moved = f.move_until(None).await.unwrap();
    one_more_account(&f, &moved).await;
    let expected = content(&f, &moved).await;
    let late = moved.pool.clone();
    drop(moved);

    let before = marker(&f.app).await.unwrap();
    let error = format!("{:#}", f.back(None).await.err().unwrap());
    assert!(error.contains("still open"), "{error}");
    assert_eq!(marker(&f.app).await.unwrap(), before);
    assert!(f.path().exists());
    assert_eq!(f.beside("aside"), 0);

    let end = async {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        late.close().await;
    };
    let (done, ()) = tokio::join!(f.back(None), end);
    assert!(done.unwrap().is_some());
    assert!(!f.path().exists() && companions(&f).is_empty());
    let back = f.find(false).await.unwrap();
    assert_eq!(content(&f, &back).await, expected);
    assert_eq!(people_set_aside(&f).await, 3);
}

/// The last change of a program that was killed is only in the log beside the file.
#[tokio::test]
async fn the_way_back_keeps_what_is_only_in_the_log() {
    let f = Fixture::new().await;
    let moved = f.move_until(None).await.unwrap();
    one_more_account(&f, &moved).await;
    let expected = content(&f, &moved).await;
    // As a kill leaves them; closing would write the log back.
    let folder = f.path().parent().unwrap().to_owned();
    let log = folder.join("app_accounts.db-wal");
    let kept = [
        (f.path(), folder.join("kept")),
        (log.clone(), folder.join("kept-log")),
    ];
    for (from, to) in &kept {
        std::fs::copy(from, to).unwrap();
    }
    closed(moved).await;
    for (to, from) in &kept {
        std::fs::rename(from, to).unwrap();
    }
    assert!(std::fs::metadata(&log).unwrap().len() > 0);

    let stopped = format!(
        "{:#}",
        f.back(Some(Step::BackCommitted)).await.err().unwrap()
    );
    assert!(stopped.contains("stopped at BackCommitted"), "{stopped}");
    // A stop right before the rename: there is one file to rename, complete by itself.
    assert!(f.path().exists() && companions(&f).is_empty());
    assert!(f.back(None).await.unwrap().is_none());
    assert!(!f.path().exists());
    let back = f.find(false).await.unwrap();
    assert_eq!(content(&f, &back).await, expected);
    assert_eq!(people_set_aside(&f).await, 3);
}

#[tokio::test]
async fn a_start_refuses_a_missing_damaged_or_foreign_accounts_file() {
    let f = Fixture::new().await;
    let other = Fixture::new().await;
    for installation in [&f, &other] {
        let moved = installation.move_until(None).await.unwrap();
        // Closed, so that the file is complete without its log.
        closed(moved).await;
    }
    let kept = f.root.path().join("kept.db");
    std::fs::rename(f.path(), &kept).unwrap();
    let refused = |what: &'static str| {
        let f = &f;
        async move {
            let before = std::fs::read(f.path()).ok();
            for move_now in [false, true] {
                let error = f.find(move_now).await.err().unwrap();
                assert!(
                    // What to do, with the files that would spoil a copy from a backup.
                    [
                        "app_accounts.db",
                        "Stop the app",
                        "same backup",
                        "-wal",
                        "-shm"
                    ]
                    .iter()
                    .all(|part| format!("{error:#}").contains(part)),
                    "{what}: {error:#}"
                );
                assert!(std::fs::read(f.path()).ok() == before, "{what}: changed");
                for end in ["-wal", "-shm", "-journal"] {
                    let mut beside = f.path().into_os_string();
                    beside.push(end);
                    assert!(!Path::new(&beside).exists(), "{what}: {end}");
                }
            }
        }
    };
    refused("missing").await;
    assert!(!f.path().exists(), "no empty file in its place");
    std::fs::write(f.path(), b"").unwrap();
    refused("empty").await;
    std::fs::write(f.path(), vec![7_u8; 8192]).unwrap();
    refused("damaged").await;
    std::fs::copy(other.path(), f.path()).unwrap();
    refused("another installation's").await;
    // The right file by its number, with a key that this installation cannot open.
    std::fs::copy(&kept, f.path()).unwrap();
    let file = SqlitePool::connect(&format!("sqlite://{}", f.path().display()))
        .await
        .unwrap();
    sqlx::query("UPDATE accounts_file SET wrapped_key=zeroblob(length(wrapped_key))")
        .execute(&file)
        .await
        .unwrap();
    close_pool(&file).await;
    refused("with a foreign key").await;
    std::fs::rename(&kept, f.path()).unwrap();
    assert!(f.find(false).await.is_ok());
}

#[tokio::test]
async fn an_old_log_beside_the_new_name_stops_the_move() {
    let f = Fixture::new().await;
    let folder = f.path().parent().unwrap().to_owned();
    std::fs::create_dir_all(&folder).unwrap();
    let log = folder.join("app_accounts.db-wal");
    std::fs::write(&log, b"old").unwrap();
    let error = f.move_until(None).await.err().unwrap();
    assert!(format!("{error:#}").contains("-wal"), "{error:#}");
    assert_eq!(marker(&f.app).await.unwrap(), Marker::None);
    std::fs::remove_file(log).unwrap();
    assert!(f.move_until(None).await.is_ok());
}

#[tokio::test]
async fn an_older_app_database_beside_the_accounts_file_is_refused() {
    let f = Fixture::new().await;
    drop(f.move_until(None).await.unwrap());
    sqlx::query("DELETE FROM accounts_place")
        .execute(&f.app)
        .await
        .unwrap();
    for move_now in [false, true] {
        let error = f.find(move_now).await.err().unwrap();
        assert!(format!("{error:#}").contains("older copy"), "{error:#}");
    }
    assert!(f.path().exists());
    assert_eq!(f.beside("aside"), 0);
}

#[tokio::test]
async fn nothing_moves_while_another_program_uses_the_accounts() {
    let f = Fixture::new().await;
    let other_program = f.find(false).await.unwrap();
    assert!(f.move_until(None).await.is_err());
    assert_eq!(marker(&f.app).await.unwrap(), Marker::None);
    drop(other_program);
    // A loop of a version that knows no lock.
    sqlx::query(
        "INSERT INTO loop_members(idx,n,owner,started_at,updated_at,serving)
        VALUES(0,1,'older',unixepoch(),unixepoch(),1)",
    )
    .execute(&f.app)
    .await
    .unwrap();
    let error = f.move_until(None).await.err().unwrap();
    assert!(error.to_string().contains("agent loop"), "{error}");
    sqlx::query("DELETE FROM loop_members")
        .execute(&f.app)
        .await
        .unwrap();
    assert!(f.move_until(None).await.is_ok());
}

#[tokio::test]
async fn two_programs_starting_together_move_the_accounts_once() {
    let f = Fixture::new().await;
    let (one, two) = tokio::join!(f.move_until(None), f.move_until(None));
    let (one, two) = (one.unwrap(), two.unwrap());
    assert!(one.place.cipher.is_some() && two.place.cipher.is_some());
    assert_eq!(content(&f, &one).await, content(&f, &two).await);
    assert_eq!(f.beside("aside"), 0);
}

#[tokio::test]
async fn a_mail_that_cannot_be_opened_does_not_hold_up_the_others() {
    let f = Fixture::new().await;
    let moved = f.move_until(None).await.unwrap();
    // The waiting one, spoiled, and a good one behind it.
    sqlx::query("UPDATE mail_stage SET content=x'00'")
        .execute(&moved.pool)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO mail_stage(stage,user_id,kind,to_lookup,created_at,expires_at,status,content)
        VALUES('mail-two','someone','password_reset',x'06',2,9999999999,'queued',?)",
    )
    .bind(Keys(&f.codec, &moved).seal(&json!({"said":"two"})).unwrap())
    .execute(&moved.pool)
    .await
    .unwrap();
    let repo = f.repo(&moved);
    assert_eq!(repo.hand_over_mail(100).await.unwrap(), 1);
    assert_eq!(repo.hand_over_mail(101).await.unwrap(), 0);
    let failed = "SELECT COUNT(*) FROM mail_stage WHERE status='failed' AND content IS NOT NULL";
    assert_eq!(count(&moved.pool, failed).await, 1);
    let expected = content(&f, &moved).await;
    let mail: Vec<u8> = sqlx::query_scalar("SELECT content FROM mail_outbox")
        .fetch_one(&f.app)
        .await
        .unwrap();
    assert_eq!(f.codec.unseal(&mail).unwrap()["said"], "two");
    // Nor does it stop the way back.
    closed(moved).await;
    f.back(None).await.unwrap();
    assert_eq!(content(&f, &f.find(false).await.unwrap()).await, expected);
}

#[tokio::test]
async fn an_unknown_record_stored_like_a_sign_in_stops_the_move() {
    let f = Fixture::new().await;
    sqlx::query("INSERT INTO docs(key,value) VALUES('auth:new_rule:X1',?)")
        .bind(f.codec.seal(&json!({})).unwrap())
        .execute(&f.app)
        .await
        .unwrap();
    // Only the form is told.
    let error = format!("{:#}", f.move_until(None).await.err().unwrap());
    assert!(error.contains("auth:aaa_aaaa:a9"), "{error}");
    assert!(!error.contains("new_rule"), "{error}");
    assert_eq!(marker(&f.app).await.unwrap(), Marker::None);
    assert!(
        f.find(false).await.is_ok(),
        "an ordinary start only counts it"
    );
}

#[tokio::test]
async fn the_count_finds_what_would_stop_the_move() {
    let f = Fixture::new().await;
    let mut db = f.app.acquire().await.unwrap();
    let open = |sealed: &[u8]| f.codec.unseal(sealed);
    let found = unreadable(&mut db, &open).await.unwrap();
    assert!(found.iter().all(|table| table.unopened == 0));
    sqlx::query("UPDATE account_factors SET value=x'0102'")
        .execute(&mut *db)
        .await
        .unwrap();
    let found = unreadable(&mut db, &open).await.unwrap();
    let broken: Vec<_> = found
        .iter()
        .filter(|table| table.unopened > 0)
        .map(|table| (table.table, table.rows, table.unopened))
        .collect();
    assert_eq!(broken, [("account_factors", 1, 1)]);
}

#[tokio::test]
async fn only_counted_tries_may_have_an_empty_value() {
    for (table, empty) in [
        (
            "account_tokens",
            "UPDATE account_tokens SET value=x'' WHERE purpose='reauth'",
        ),
        // Too short is not empty.
        (
            "account_tokens",
            "UPDATE account_tokens SET value=x'00' WHERE purpose='wrong_try'",
        ),
        ("account_factors", "UPDATE account_factors SET value=x''"),
        (
            "user_profiles",
            "UPDATE user_profiles SET value=x'' WHERE rowid=1",
        ),
    ] {
        let f = Fixture::new().await;
        let counts = |found: Option<Value>| {
            let found = found.unwrap();
            let unopened = found["rows_and_unopened"][table][1].clone();
            (found["unopened"].clone(), unopened)
        };
        let before = place::unreadable_counts(&f.app, &f.codec).await.unwrap();
        assert_eq!(counts(before), (json!(0), json!(0)));
        let changed = sqlx::query(empty).execute(&f.app).await.unwrap();
        assert_eq!(changed.rows_affected(), 1, "{empty}");
        let after = place::unreadable_counts(&f.app, &f.codec).await.unwrap();
        assert_eq!(counts(after), (json!(1), json!(1)), "{empty}");
        let error = format!("{:#}", f.move_until(None).await.err().unwrap());
        assert!(error.contains(table), "{error}");
        assert_eq!(marker(&f.app).await.unwrap(), Marker::None);
    }
}

/// Every file and folder below `path`.
fn everything_in(path: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(path).unwrap() {
        let entry = entry.unwrap().path();
        if entry.is_dir() {
            found.extend(everything_in(&entry));
        }
        found.push(entry);
    }
    found.sort();
    found
}

#[tokio::test]
async fn the_trial_copy_changes_nothing_and_lets_others_write() {
    let f = Fixture::new().await;
    let files = everything_in(f.root.path());
    let expected = content(&f, &f.find(false).await.unwrap()).await;
    let mut watch = f.app.acquire().await.unwrap();
    let version = "PRAGMA data_version";
    let before: i64 = sqlx::query_scalar(version)
        .fetch_one(&mut *watch)
        .await
        .unwrap();
    let mut old = f.app.begin().await.unwrap();
    place::trial_copy(&mut old, &f.codec).await.unwrap();
    let after: i64 = sqlx::query_scalar(version)
        .fetch_one(&mut *watch)
        .await
        .unwrap();
    assert_eq!(after, before, "app.db was written");
    // The trial's transaction is still open.
    sqlx::query("INSERT INTO docs(key,value) VALUES('something_else',x'00')")
        .execute(&mut *watch)
        .await
        .unwrap();
    old.rollback().await.unwrap();
    drop(watch);
    assert_eq!(everything_in(f.root.path()), files);
    assert_eq!(marker(&f.app).await.unwrap(), Marker::None);
    let left = content(&f, &f.find(false).await.unwrap()).await;
    assert_eq!(left, expected);
}

#[tokio::test]
async fn the_trial_copy_finds_what_the_count_does_not() {
    let f = Fixture::new().await;
    let mut db = f.app.acquire().await.unwrap();
    sqlx::raw_sql("PRAGMA foreign_keys=OFF")
        .execute(&mut *db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO user_profiles(user_id,value) VALUES('nobody',?)")
        .bind(f.codec.seal(&json!({})).unwrap())
        .execute(&mut *db)
        .await
        .unwrap();
    sqlx::raw_sql("PRAGMA foreign_keys=ON")
        .execute(&mut *db)
        .await
        .unwrap();
    drop(db);
    let counts = place::unreadable_counts(&f.app, &f.codec).await.unwrap();
    assert_eq!(counts.unwrap()["unopened"], 0);
    let mut old = f.app.begin().await.unwrap();
    let tried = place::trial_copy(&mut old, &f.codec).await.unwrap_err();
    old.rollback().await.unwrap();
    let moved = f.move_until(None).await.err().unwrap();
    assert_eq!(format!("{tried:#}"), format!("{moved:#}"));
    assert!(!format!("{tried:#}").contains("nobody"), "{tried:#}");
    assert_eq!(marker(&f.app).await.unwrap(), Marker::None);
}

#[tokio::test]
async fn a_try_counted_after_the_move_comes_back() {
    let f = Fixture::new().await;
    let moved = f.move_until(None).await.unwrap();
    assert!(
        place::unreadable_counts(&f.app, &f.codec)
            .await
            .unwrap()
            .is_none(),
        "nothing is left to count"
    );
    sqlx::query(
        "INSERT INTO account_tokens(token_hash,user_id,purpose,to_lookup,created_at,expires_at,value)
        VALUES(x'0a','someone','wrong_try',x'08',2,9999999999,x'')",
    )
    .execute(&moved.pool)
    .await
    .unwrap();
    let expected = content(&f, &moved).await;
    closed(moved).await;
    f.back(None).await.unwrap();
    assert_eq!(content(&f, &f.find(false).await.unwrap()).await, expected);
}

#[tokio::test]
async fn more_rows_than_one_page_all_move() {
    let f = Fixture::new().await;
    let value = f.codec.seal(&json!({"many": true})).unwrap();
    let mut tx = f.app.begin().await.unwrap();
    for number in 0..1_100 {
        // Other rows lie between them.
        for key in [
            format!("auth:{:064x}", number + 1_000),
            format!("other:{number}"),
        ] {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?)")
                .bind(key)
                .bind(&value)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        sqlx::query("INSERT INTO account_tiers(user_id,tier_id,admin_tier) VALUES(?,'pro','pro')")
            .bind(format!("person-{number}"))
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let moved = f.move_until(None).await.unwrap();
    let sign_ins = "SELECT COUNT(*) FROM docs WHERE key GLOB 'auth:*'";
    assert_eq!(count(&moved.pool, sign_ins).await, 1_101);
    let tiers = "SELECT COUNT(*) FROM account_tiers WHERE user_id GLOB 'person-*'";
    assert_eq!(count(&moved.pool, tiers).await, 1_100);
}

#[tokio::test]
async fn a_start_does_not_use_a_file_that_was_copied_back_meanwhile() {
    let f = Fixture::new().await;
    drop(f.move_until(None).await.unwrap());
    let Marker::OwnFile(id) = marker(&f.app).await.unwrap() else {
        panic!("not moved");
    };
    // The way back stops after its commit, with the file still in its place.
    assert!(f.back(Some(Step::BackCommitted)).await.is_err());
    assert!(f.path().exists());
    let late = place::own_file(f.root.path(), &f.app, &f.codec, &id).await;
    assert!(late.is_err(), "the marker was read before");
    assert!(f.find(false).await.unwrap().place.cipher.is_none());
}

#[tokio::test]
async fn a_start_waits_for_the_last_moment_of_a_move() {
    let f = Fixture::new().await;
    drop(f.move_until(None).await.unwrap());
    let alone = std::fs::File::open(f.root.path().join("user_accounts/use.lock")).unwrap();
    alone.lock().unwrap();
    let end = async {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        drop(alone);
    };
    let (found, ()) = tokio::join!(f.find(false), end);
    assert!(found.is_ok());
}

/// The columns the old tables in app.db have since the move. The way back writes the file's
/// columns there, so until the old tables are gone (step 4) a new column has to be added in both
/// places: in app.db also when the accounts have their own file. Then change this list.
#[tokio::test]
async fn a_new_column_is_added_to_the_old_tables_too() {
    let f = Fixture::new().await;
    let moved = f.move_until(None).await.unwrap();
    for (table, columns) in [
        (
            "user_accounts",
            "user_id,username,value,auth_epoch,is_test_account,widget_trial_started,\
             has_second_factor,email_lookup",
        ),
        ("user_profiles", "user_id,value"),
        ("account_instance", "instance,user_id"),
        (
            "account_tokens",
            "token_hash,user_id,purpose,to_lookup,created_at,expires_at,used_at,value,tries",
        ),
        ("account_factors", "user_id,value"),
        (
            "account_passkeys",
            "credential_id,user_id,user_handle,created_at,last_used_at,sign_count,value",
        ),
        (
            "auth_ceremonies",
            "challenge_hash,purpose,user_id,bound,handle,created_at,expires_at,used_at",
        ),
        ("password_reset_requests", "id,lookup,created_at"),
        ("guest_details", "entry,at,value"),
        (
            "mail_stage",
            "id,stage,user_id,kind,to_lookup,created_at,expires_at,status,content",
        ),
        (
            "account_tiers",
            "user_id,tier_id,admin_tier,grant_until,paid_until,paid_tier,since",
        ),
        (
            "tier_changes",
            "change,user_id,tier,source,grant_until,paid_until,since",
        ),
        ("tier_change_counter", "id,newest,kept"),
        ("docs", "key,value"),
        ("events", "seq,session_id,kind,payload,run_id"),
    ] {
        for pool in [&f.app, &moved.pool] {
            let found: Vec<String> =
                sqlx::query_scalar("SELECT name FROM pragma_table_info(?) ORDER BY cid")
                    .bind(table)
                    .fetch_all(pool)
                    .await
                    .unwrap();
            assert_eq!(found.join(","), columns, "{table}");
        }
    }
}

#[tokio::test]
async fn all_sign_ins_end_wherever_the_accounts_are() {
    for own_file in [false, true] {
        let f = Fixture::new().await;
        for key in [
            "embed:credential:a",
            "embed:resume:a",
            "notification_reader:a",
            "other:a",
        ] {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,x'00')")
                .bind(key)
                .execute(&f.app)
                .await
                .unwrap();
        }
        sqlx::raw_sql(
            "CREATE TABLE embed_resume(key TEXT PRIMARY KEY,user_id TEXT,expires_at INTEGER);
            INSERT INTO embed_resume VALUES('a','someone',9);
            CREATE TABLE shared_invitations(id TEXT PRIMARY KEY,revoked INTEGER);
            INSERT INTO shared_invitations VALUES('open',0),('withdrawn',1);",
        )
        .execute(&f.app)
        .await
        .unwrap();
        let running = if own_file {
            f.move_until(None).await.unwrap()
        } else {
            f.find(false).await.unwrap()
        };
        let people = count(&running.pool, "SELECT COUNT(*) FROM user_accounts").await;
        // Never beside a running program.
        assert!(place::end_all_sign_ins(f.root.path()).await.is_err());
        drop(running);
        assert!(place::end_all_sign_ins(f.root.path()).await.unwrap() > 0);
        assert_eq!(place::end_all_sign_ins(f.root.path()).await.unwrap(), 0);

        let after = f.find(false).await.unwrap();
        for pool in [&after.pool, &f.app] {
            for left in [
                "SELECT COUNT(*) FROM docs WHERE key GLOB 'auth:*' AND length(key)=69",
                "SELECT COUNT(*) FROM account_tokens",
                "SELECT COUNT(*) FROM auth_ceremonies",
            ] {
                assert_eq!(count(pool, left).await, 0, "{own_file} {left}");
            }
        }
        for (rows, expected) in [
            (
                "docs WHERE key GLOB 'embed:*' OR key GLOB 'notification_reader:*'",
                0,
            ),
            ("embed_resume", 0),
            ("shared_invitations WHERE revoked=0", 0),
            ("shared_invitations", 2),
            ("push_device", 0),
            (
                "docs WHERE key='other:a' OR key='auth:registration_policy'",
                2,
            ),
        ] {
            let found = count(&f.app, &format!("SELECT COUNT(*) FROM {rows}")).await;
            assert_eq!(found, expected, "{rows}");
        }
        // The accounts themselves, and the first administrator's old record, stay.
        let left = count(&after.pool, "SELECT COUNT(*) FROM user_accounts").await;
        assert_eq!(left, people);
        let first = "SELECT COUNT(*) FROM docs WHERE key='admin'";
        assert_eq!(count(&after.pool, first).await, 1);
    }
}

#[tokio::test]
async fn the_check_makes_nothing_in_an_empty_folder() {
    // Nothing is made in a folder without a database, least of all a new key.
    let empty = tempfile::tempdir().unwrap();
    assert!(place::run_check(empty.path()).await.is_err());
    assert_eq!(std::fs::read_dir(empty.path()).unwrap().count(), 0);

    let f = Fixture::new().await;
    let mut db = f.app.acquire().await.unwrap();
    assert!(!has_moved(&mut db).await.unwrap());
    drop(f.move_until(None).await.unwrap());
    assert!(has_moved(&mut db).await.unwrap());
}

/// Whether the accounts moved or not: the start says which folder it could not read.
#[tokio::test]
async fn an_unreadable_folder_is_named() {
    for moved in [false, true] {
        let f = Fixture::new().await;
        if moved {
            closed(f.move_until(None).await.unwrap()).await;
        }
        let folder = f.path().parent().unwrap().to_owned();
        if folder.exists() {
            std::fs::rename(&folder, folder.with_extension("kept")).unwrap();
        }
        // Not a folder: unreadable for every user, also for root in a test container.
        std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
        std::fs::write(&folder, "").unwrap();
        let error = format!("{:#}", f.find(false).await.err().unwrap());
        assert!(
            error.contains("app_accounts") && error.contains("cannot be read"),
            "{error}"
        );
    }
}
