//! The start on the accounts' own file, on made-up accounts: a new installation, what a stopped
//! first start leaves, and everything a start refuses.
#![allow(clippy::unwrap_used)]
use super::place::{self, find, Accounts};
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::path::PathBuf;
use webagent_accounts::account_database::{marker, Marker};
use webagent_accounts::{old_rows, RecordCodec, Repository};
use webagent_storage::codec::Codec;
use webagent_storage::pool::{close_pool, open_pool, APP_ACCOUNTS_DATABASE};

/// Seals as a program does that opened `accounts`.
struct Keys<'a>(&'a Codec, &'a Accounts);
impl RecordCodec for Keys<'_> {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.1.place.cipher.as_ref().unwrap().seal(value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        self.1.place.cipher.as_ref().unwrap().unseal(value)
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
    /// An installation before its first start.
    async fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let app = open_pool(&root.path().join("db/app.db"), true, false)
            .await
            .unwrap();
        let codec = Codec::new(&[7; 32]).unwrap();
        Self { root, app, codec }
    }
    fn path(&self) -> PathBuf {
        self.root.path().join(APP_ACCOUNTS_DATABASE)
    }
    fn beside(&self, end: &str) -> PathBuf {
        let mut name = self.path().into_os_string();
        name.push(end);
        name.into()
    }
    async fn find(&self) -> Result<Accounts> {
        let lock = place::starting(self.root.path()).await?;
        find(self.root.path(), &self.app, &self.codec, lock).await
    }
    fn repo<'a>(&'a self, accounts: &'a Accounts) -> Repository<'a, Keys<'a>> {
        Repository::new(&accounts.pool, &self.app, Keys(&self.codec, accounts))
    }
    /// A start with everything the ordinary one does to the accounts' tables.
    async fn start(&self) -> Result<Accounts> {
        let accounts = self.find().await?;
        self.repo(&accounts).initialize().await?;
        webagent_storage::revisions::install_accounts(&accounts.pool).await?;
        webagent_accounts::ensure_tier_tables(&accounts.pool, 0, false).await?;
        self.repo(&accounts).repair_index().await?;
        Ok(accounts)
    }
    async fn add_person(&self, accounts: &Accounts, name: &str) {
        self.repo(accounts)
            .create_user_account(
                name,
                "long-fixture-password-hash",
                webagent_access::initial_user_access(),
            )
            .await
            .unwrap();
    }
    async fn forget_marker(&self) {
        sqlx::query("DELETE FROM accounts_place")
            .execute(&self.app)
            .await
            .unwrap();
    }
    async fn open_file(&self) -> SqlitePool {
        SqlitePool::connect(&format!("sqlite://{}", self.path().display()))
            .await
            .unwrap()
    }
    /// Changes the closed accounts' file and leaves it complete without a log.
    async fn change_file(&self, sql: &str) {
        let file = self.open_file().await;
        sqlx::raw_sql(sql).execute(&file).await.unwrap();
        close_pool(&file).await;
    }
}

/// The end of a program.
async fn closed(accounts: Accounts) {
    close_pool(&accounts.pool).await;
}
async fn count(pool: &SqlitePool, sql: &str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}
const PEOPLE: &str = "SELECT COUNT(*) FROM user_accounts";

#[tokio::test]
async fn a_new_installation_keeps_its_accounts_in_their_own_file() {
    let f = Fixture::new().await;
    let accounts = f.start().await.unwrap();
    f.add_person(&accounts, "first-person").await;
    let guest = f
        .repo(&accounts)
        .create_guest_account(webagent_access::initial_guest_access())
        .await;
    assert!(guest.is_ok());
    closed(accounts).await;

    let again = f.start().await.unwrap();
    assert_eq!(count(&again.pool, PEOPLE).await, 2);
    let found = f
        .repo(&again)
        .account_state_by_username("first-person")
        .await;
    assert!(found.unwrap().is_some());
    let old = "SELECT COUNT(*) FROM sqlite_master WHERE name IN ('user_accounts','guest_details')";
    assert_eq!(count(&f.app, old).await, 0, "no account table in app.db");
    assert_eq!(count(&f.app, "SELECT COUNT(*) FROM account_index").await, 2);
    assert!(!f.beside(".new").exists());
}

/// What each stop of a first start leaves: the unfinished file, or the complete one that app.db
/// does not know yet.
#[tokio::test]
async fn a_first_start_that_stopped_is_made_again() {
    let f = Fixture::new().await;
    std::fs::create_dir_all(f.path().parent().unwrap()).unwrap();
    std::fs::write(f.beside(".new"), b"half a file").unwrap();
    closed(f.start().await.unwrap()).await;
    assert!(!f.beside(".new").exists());

    let Marker::OwnFile(first) = marker(&f.app).await.unwrap() else {
        panic!("no file")
    };
    f.forget_marker().await;
    f.change_file("UPDATE accounts_file SET state='copied'")
        .await;
    let accounts = f.start().await.unwrap();
    f.add_person(&accounts, "first-person").await;
    closed(accounts).await;
    let Marker::OwnFile(second) = marker(&f.app).await.unwrap() else {
        panic!("no file")
    };
    assert_ne!(first, second);

    // The stop right after app.db knew the file: it is used, not made again.
    f.change_file("UPDATE accounts_file SET state='copied'")
        .await;
    let accounts = f.start().await.unwrap();
    assert_eq!(count(&accounts.pool, PEOPLE).await, 1);
    let state = "SELECT COUNT(*) FROM accounts_file WHERE state='in_use'";
    assert_eq!(count(&accounts.pool, state).await, 1);
}

#[tokio::test]
async fn an_older_app_database_beside_the_accounts_file_is_refused() {
    let f = Fixture::new().await;
    let accounts = f.start().await.unwrap();
    f.add_person(&accounts, "first-person").await;
    closed(accounts).await;
    f.forget_marker().await;
    for state in ["in_use", "copied"] {
        f.change_file(&format!("UPDATE accounts_file SET state='{state}'"))
            .await;
        let before = std::fs::read(f.path()).unwrap();
        let error = f.find().await.err().unwrap();
        assert!(format!("{error:#}").contains("older copy"), "{error:#}");
        assert!(std::fs::read(f.path()).unwrap() == before, "{state}");
    }
}

/// Accounts from before they had a file of their own are never passed over in silence.
#[tokio::test]
async fn accounts_in_the_application_database_are_refused() {
    for (sql, said) in [
        (
            "CREATE TABLE user_accounts(user_id TEXT PRIMARY KEY);
            INSERT INTO user_accounts VALUES('someone');",
            "still in app.db",
        ),
        (
            "INSERT INTO docs(key,value) VALUES('admin',x'00');",
            "still in app.db",
        ),
        (
            "CREATE TABLE accounts_place(id INTEGER PRIMARY KEY CHECK(id=1),
                state TEXT NOT NULL CHECK(state IN ('own_file','copied_back')),
                file_id TEXT NOT NULL,rows TEXT NOT NULL,at INTEGER NOT NULL);
            INSERT INTO accounts_place VALUES(1,'copied_back','one','{}',1);",
            "copied back",
        ),
    ] {
        let f = Fixture::new().await;
        sqlx::raw_sql(sql).execute(&f.app).await.unwrap();
        let error = format!("{:#}", f.find().await.err().unwrap());
        assert!(
            error.contains(said) && error.contains("Older accounts"),
            "{error}"
        );
        assert!(!f.path().exists() && !f.beside(".new").exists(), "{said}");
    }
}

#[tokio::test]
async fn a_start_refuses_a_missing_damaged_or_foreign_accounts_file() {
    let f = Fixture::new().await;
    let other = Fixture::new().await;
    for installation in [&f, &other] {
        closed(installation.start().await.unwrap()).await;
    }
    let kept = f.root.path().join("kept.db");
    std::fs::rename(f.path(), &kept).unwrap();
    let refused = |what: &'static str| {
        let f = &f;
        async move {
            let before = std::fs::read(f.path()).ok();
            let error = f.find().await.err().unwrap();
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
                assert!(!f.beside(end).exists(), "{what}: {end}");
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
    f.change_file("UPDATE accounts_file SET wrapped_key=zeroblob(length(wrapped_key))")
        .await;
    refused("with a foreign key").await;
    // A table that the start would otherwise make again, empty.
    std::fs::copy(&kept, f.path()).unwrap();
    f.change_file("DROP TABLE account_factors").await;
    refused("without one of its tables").await;
    std::fs::rename(&kept, f.path()).unwrap();
    assert!(f.find().await.is_ok());
}

#[tokio::test]
async fn an_unreadable_folder_is_named() {
    for started_before in [false, true] {
        let f = Fixture::new().await;
        if started_before {
            closed(f.start().await.unwrap()).await;
        }
        let folder = f.path().parent().unwrap().to_owned();
        if folder.exists() {
            std::fs::rename(&folder, folder.with_extension("kept")).unwrap();
        }
        // Not a folder: unreadable for every user, also for root in a test container.
        std::fs::create_dir_all(folder.parent().unwrap()).unwrap();
        std::fs::write(&folder, "").unwrap();
        let error = format!("{:#}", f.find().await.err().unwrap());
        assert!(error.contains("app_accounts"), "{error}");
        assert!(folder.is_file(), "left as it was");
    }
}

#[tokio::test]
async fn two_programs_starting_together_make_one_file() {
    let f = Fixture::new().await;
    let (one, two) = tokio::join!(f.start(), f.start());
    let (one, two) = (one.unwrap(), two.unwrap());
    f.add_person(&one, "first-person").await;
    assert_eq!(count(&two.pool, PEOPLE).await, 1);
}

#[tokio::test]
async fn a_start_waits_for_a_program_that_has_the_accounts_for_itself() {
    let f = Fixture::new().await;
    closed(f.start().await.unwrap()).await;
    let alone = std::fs::File::open(f.root.path().join("user_accounts/use.lock")).unwrap();
    alone.lock().unwrap();
    let end = async {
        tokio::time::sleep(std::time::Duration::from_millis(400)).await;
        drop(alone);
    };
    let (found, ()) = tokio::join!(f.find(), end);
    assert!(found.is_ok());
}

/// The account tables that older versions left in app.db; `user_profiles` refers to the first one.
const OLD_TABLES: [&str; 13] = [
    "user_accounts",
    "user_profiles",
    "account_instance",
    "account_tokens",
    "account_factors",
    "account_passkeys",
    "auth_ceremonies",
    "password_reset_requests",
    "guest_details",
    "mail_stage",
    "account_tiers",
    "tier_changes",
    "tier_change_counter",
];
/// Stands in every old row, to look for it in the bytes of the database.
const OLD_VALUE: &str = "value-of-an-old-row";

/// Puts into app.db what the move of the accounts left there, on an installation with two people
/// and the first administrator; a third old account is of someone who deleted theirs since.
async fn leave_old_rows(f: &Fixture) {
    let accounts = f.start().await.unwrap();
    for name in ["first-person", "second-person"] {
        f.add_person(&accounts, name).await;
    }
    sqlx::raw_sql(
        "INSERT INTO user_accounts(user_id,username,value) VALUES('admin','operator',x'00');
        INSERT INTO docs(key,value) VALUES('admin',x'00');",
    )
    .execute(&accounts.pool)
    .await
    .unwrap();
    let people: Vec<String> = sqlx::query_scalar("SELECT user_id FROM user_accounts")
        .fetch_all(&accounts.pool)
        .await
        .unwrap();
    let events: Vec<(i64, String)> = sqlx::query_as("SELECT seq,kind FROM events")
        .fetch_all(&accounts.pool)
        .await
        .unwrap();
    assert!(events.len() > 1);
    f.repo(&accounts).repair_index().await.unwrap();
    closed(accounts).await;

    for table in OLD_TABLES {
        let id = match table {
            "user_profiles" => "user_id TEXT PRIMARY KEY REFERENCES user_accounts(user_id)",
            "account_instance" => "instance INTEGER PRIMARY KEY AUTOINCREMENT,user_id TEXT",
            _ => "user_id TEXT PRIMARY KEY",
        };
        sqlx::raw_sql(&format!("CREATE TABLE {table}({id},value TEXT)"))
            .execute(&f.app)
            .await
            .unwrap();
        for person in people.iter().map(String::as_str).chain(["gone-since"]) {
            sqlx::query(&format!("INSERT INTO {table}(user_id,value) VALUES(?,?)"))
                .bind(person)
                .bind(OLD_VALUE)
                .execute(&f.app)
                .await
                .unwrap();
        }
    }
    for (seq, kind) in events {
        sqlx::query("INSERT INTO events(seq,session_id,kind,payload) VALUES(?,'',?,?)")
            .bind(seq)
            .bind(kind)
            .bind(OLD_VALUE)
            .execute(&f.app)
            .await
            .unwrap();
    }
    sqlx::raw_sql(
        "INSERT INTO docs(key,value) VALUES('admin','value-of-an-old-row'),
            ('auth:registration_policy','stays'),('other:a','stays');
        INSERT INTO events(session_id,kind,payload) VALUES('','agent_status_changed','stays'),
            ('a-chat','account_created','stays');
        CREATE TRIGGER moved_docs_insert BEFORE INSERT ON docs WHEN NEW.key='admin'
            BEGIN SELECT RAISE(ABORT,'The accounts have a file of their own'); END;
        CREATE TRIGGER moved_events_update BEFORE UPDATE ON events WHEN NEW.kind='account_created'
            BEGIN SELECT RAISE(ABORT,'The accounts have a file of their own'); END;",
    )
    .execute(&f.app)
    .await
    .unwrap();
}
/// How many of the old tables and triggers app.db has.
async fn old_parts(f: &Fixture) -> i64 {
    let names = OLD_TABLES.map(|table| format!("'{table}'")).join(",");
    count(
        &f.app,
        &format!(
            "SELECT COUNT(*) FROM sqlite_master WHERE type IN ('table','trigger')
            AND (name IN ({names}) OR name GLOB 'moved_*')"
        ),
    )
    .await
}
/// Everything in app.db that is not about the old rows.
async fn kept(f: &Fixture) -> Vec<(String, String)> {
    sqlx::query_as(
        "SELECT 'doc',key||CAST(value AS TEXT) FROM docs WHERE key<>'admin'
        UNION ALL SELECT 'event',seq||kind FROM events WHERE CAST(payload AS TEXT)='stays'
        UNION ALL SELECT 'number',CAST(seq AS TEXT) FROM sqlite_sequence WHERE name='events'
        UNION ALL SELECT 'person',user_id FROM account_index
        UNION ALL SELECT 'place',state||file_id FROM accounts_place ORDER BY 1,2",
    )
    .fetch_all(&f.app)
    .await
    .unwrap()
}
const OLD_ROWS: &str = "SELECT (SELECT COUNT(*) FROM docs WHERE key='admin')
    +(SELECT COUNT(*) FROM events WHERE CAST(payload AS TEXT)='value-of-an-old-row')";

#[tokio::test]
async fn the_old_rows_go_once_and_everything_else_stays() {
    let f = Fixture::new().await;
    leave_old_rows(&f).await;
    let before = kept(&f).await;
    assert_eq!(old_parts(&f).await, 15);

    // Both programs start together.
    let (one, two) = tokio::join!(f.start(), f.start());
    let (one, two) = (one.unwrap(), two.unwrap());
    assert_eq!(old_parts(&f).await, 0);
    assert_eq!(count(&f.app, OLD_ROWS).await, 0);
    assert_eq!(kept(&f).await, before);
    assert_eq!(count(&one.pool, PEOPLE).await, 3);
    let record = "SELECT COUNT(*) FROM docs WHERE key='admin'";
    assert_eq!(count(&one.pool, record).await, 0);
    closed(one).await;
    closed(two).await;

    // Also their bytes are gone, and later starts change nothing.
    closed(f.start().await.unwrap()).await;
    assert_eq!(kept(&f).await, before);
    close_pool(&f.app).await;
    for name in ["db/app.db", "db/app.db-wal"] {
        let bytes = std::fs::read(f.root.path().join(name)).unwrap_or_default();
        let found = bytes
            .windows(OLD_VALUE.len())
            .any(|part| part == OLD_VALUE.as_bytes());
        assert!(!found, "{name}");
    }
}

/// A stop after app.db was done: the accounts' file still has the administrator's old record.
#[tokio::test]
async fn the_next_start_finishes_what_a_stop_left() {
    let f = Fixture::new().await;
    leave_old_rows(&f).await;
    closed(f.start().await.unwrap()).await;
    f.change_file("INSERT INTO docs(key,value) VALUES('admin',x'00')")
        .await;
    let accounts = f.start().await.unwrap();
    let record = "SELECT COUNT(*) FROM docs WHERE key='admin'";
    assert_eq!(count(&accounts.pool, record).await, 0);
}

/// The rows of the application database and the record in the accounts' file go one after the other.
#[tokio::test]
async fn a_record_that_stays_does_not_hide_that_the_old_rows_are_gone() {
    let f = Fixture::new().await;
    leave_old_rows(&f).await;
    for sql in [
        "INSERT OR REPLACE INTO docs(key,value) VALUES('admin',x'00')",
        "CREATE TRIGGER keep BEFORE DELETE ON docs WHEN OLD.key='admin'
            BEGIN SELECT RAISE(ABORT,'kept'); END",
    ] {
        f.change_file(sql).await;
    }
    let record = "SELECT COUNT(*) FROM docs WHERE key='admin'";

    // The two steps one by one: the first has its counts, the second its own error.
    let file = f.open_file().await;
    let gone = old_rows::delete(&f.app, &file).await.unwrap().unwrap();
    assert!(gone["rows"]["user_accounts"].as_i64().unwrap() > 0);
    let error = old_rows::delete_record(&file).await.unwrap_err();
    assert!(error.to_string().contains("kept"), "{error}");
    close_pool(&file).await;

    // A start goes on without the second, and a later one makes up for it.
    let accounts = f.start().await.unwrap();
    assert_eq!(count(&accounts.pool, record).await, 1);
    closed(accounts).await;
    f.change_file("DROP TRIGGER keep").await;
    let accounts = f.start().await.unwrap();
    assert_eq!(count(&accounts.pool, record).await, 0);
}

/// Whatever speaks against it, all old rows stay and the app starts; without it they go.
#[tokio::test]
async fn old_rows_stay_when_something_needs_them_or_is_missing_in_the_new_file() {
    let accounts_file = "the accounts' file";
    for (place, spoil, mend) in [
        (
            "app.db",
            "CREATE TABLE still_refers(user_id TEXT REFERENCES user_accounts(user_id));",
            "DROP TABLE still_refers;",
        ),
        (
            "app.db",
            "CREATE TRIGGER still_writes AFTER INSERT ON docs
                BEGIN DELETE FROM mail_stage WHERE user_id=NEW.key; END;",
            "DROP TRIGGER still_writes;",
        ),
        (
            "app.db",
            "INSERT INTO events(seq,session_id,kind,payload)
                VALUES(900,'','password_changed','value-of-an-old-row');",
            "DELETE FROM events WHERE seq=900;",
        ),
        (
            accounts_file,
            "UPDATE user_accounts SET user_id='somebody' WHERE user_id='admin';",
            "UPDATE user_accounts SET user_id='admin' WHERE user_id='somebody';",
        ),
    ] {
        let f = Fixture::new().await;
        leave_old_rows(&f).await;
        let change = |sql: &'static str| {
            let f = &f;
            async move {
                if place == accounts_file {
                    f.change_file(sql).await;
                } else {
                    sqlx::raw_sql(sql).execute(&f.app).await.unwrap();
                }
            }
        };
        change(spoil).await;
        let rows = count(&f.app, OLD_ROWS).await;
        closed(f.find().await.unwrap()).await;
        assert_eq!(old_parts(&f).await, 15, "{spoil}");
        assert_eq!(count(&f.app, OLD_ROWS).await, rows, "{spoil}");
        change(mend).await;
        closed(f.find().await.unwrap()).await;
        assert_eq!(old_parts(&f).await, 0, "{spoil}");
        assert_eq!(count(&f.app, OLD_ROWS).await, 0, "{spoil}");
    }
}

/// A start that refuses the accounts' file deletes nothing.
#[tokio::test]
async fn old_rows_stay_when_the_accounts_file_is_refused() {
    let f = Fixture::new().await;
    leave_old_rows(&f).await;
    let rows = count(&f.app, OLD_ROWS).await;
    let aside = f.root.path().join("kept.db");
    std::fs::rename(f.path(), &aside).unwrap();
    assert!(f.find().await.is_err());
    std::fs::write(f.path(), vec![7_u8; 8192]).unwrap();
    assert!(f.find().await.is_err());
    assert_eq!(old_parts(&f).await, 15);
    assert_eq!(count(&f.app, OLD_ROWS).await, rows);
    std::fs::rename(&aside, f.path()).unwrap();
    closed(f.find().await.unwrap()).await;
    assert_eq!(old_parts(&f).await, 0);
}

#[tokio::test]
async fn all_sign_ins_end_in_both_databases() {
    let f = Fixture::new().await;
    let running = f.start().await.unwrap();
    f.add_person(&running, "first-person").await;
    let sealed = f.codec.seal(&json!({"fixture": true})).unwrap();
    for sql in [
        "INSERT INTO docs(key,value) VALUES('auth:' || printf('%064x',31),?)",
        "INSERT INTO account_tokens(token_hash,user_id,purpose,created_at,expires_at,value)
            VALUES(x'03','someone','reauth',1,2,?)",
    ] {
        sqlx::query(sql)
            .bind(&sealed)
            .execute(&running.pool)
            .await
            .unwrap();
    }
    sqlx::raw_sql(
        "INSERT INTO auth_ceremonies VALUES(x'01','passkey_login',NULL,NULL,NULL,1,2,NULL)",
    )
    .execute(&running.pool)
    .await
    .unwrap();
    // app.db has sign-ins of its own, and an old one from before the accounts moved.
    let old = format!("auth:{:064x}", 32);
    for key in [
        old.as_str(),
        "auth:registration_policy",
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

    // Never beside a running program, nor beside a loop that holds no lock.
    assert!(place::end_all_sign_ins(f.root.path()).await.is_err());
    closed(running).await;
    sqlx::raw_sql(
        "INSERT INTO loop_members(idx,n,owner,started_at,updated_at,serving)
        VALUES(0,1,'older',unixepoch(),unixepoch()+60,1)",
    )
    .execute(&f.app)
    .await
    .unwrap();
    let error = place::end_all_sign_ins(f.root.path()).await.err().unwrap();
    assert!(format!("{error:#}").contains("agent loop"), "{error:#}");
    sqlx::raw_sql("DELETE FROM loop_members")
        .execute(&f.app)
        .await
        .unwrap();
    let group = place::make_group(f.root.path(), &f.app, &f.codec, "client")
        .await
        .unwrap();
    let id = group.as_str();
    let path = f.root.path().join(format!("user_accounts/{id}/{id}.db"));
    let file = SqlitePool::connect(&format!("sqlite://{}", path.display()))
        .await
        .unwrap();
    sqlx::query("INSERT INTO docs(key,value) VALUES(?,x'00')")
        .bind(&old)
        .execute(&file)
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO client_connections(id,kind,enabled,epoch,revision,created_at,updated_at)
        VALUES('site','pass',1,1,1,1,1);
        INSERT INTO client_file(id,mark) VALUES(1,'this one')",
    )
    .execute(&file)
    .await
    .unwrap();
    close_pool(&file).await;
    assert!(place::end_all_sign_ins(f.root.path()).await.unwrap() > 0);
    assert_eq!(place::end_all_sign_ins(f.root.path()).await.unwrap(), 0);

    let file = SqlitePool::connect(&format!("sqlite://{}", path.display()))
        .await
        .unwrap();
    assert_eq!(count(&file, "SELECT COUNT(*) FROM docs").await, 0);
    // Off, whatever the file looks like, and the next opening takes it for a copy.
    let off = "SELECT COUNT(*) FROM client_connections WHERE enabled=0 AND epoch>1 AND revision>1";
    assert_eq!(count(&file, off).await, 1);
    assert_eq!(count(&file, "SELECT COUNT(*) FROM client_file").await, 0);
    close_pool(&file).await;

    // A client's file that is missing stops nothing else, and the error names its group.
    let aside = path.with_extension("aside");
    std::fs::rename(&path, &aside).unwrap();
    sqlx::query("UPDATE shared_invitations SET revoked=0 WHERE id='open'")
        .execute(&f.app)
        .await
        .unwrap();
    let error = place::end_all_sign_ins(f.root.path()).await.err().unwrap();
    assert!(format!("{error:#}").contains(id), "{error:#}");
    let open = "SELECT COUNT(*) FROM shared_invitations WHERE revoked=0";
    assert_eq!(count(&f.app, open).await, 0);
    // Nobody signs in to a group whose deletion already removed the file.
    let state = |state: &'static str| {
        sqlx::query("UPDATE account_groups SET state=? WHERE accounts_id=?")
            .bind(state)
            .bind(id)
            .execute(&f.app)
    };
    state("deleting").await.unwrap();
    assert_eq!(place::end_all_sign_ins(f.root.path()).await.unwrap(), 0);
    state("in_use").await.unwrap();
    std::fs::rename(&aside, &path).unwrap();
    let after = f.start().await.unwrap();
    for left in [
        "SELECT COUNT(*) FROM docs WHERE key GLOB 'auth:*' AND length(key)=69",
        "SELECT COUNT(*) FROM account_tokens",
        "SELECT COUNT(*) FROM auth_ceremonies",
    ] {
        assert_eq!(count(&after.pool, left).await, 0, "{left}");
    }
    for (rows, expected) in [
        ("docs WHERE key GLOB 'auth:*' AND length(key)=69", 0),
        (
            "docs WHERE key GLOB 'embed:*' OR key GLOB 'notification_reader:*'",
            0,
        ),
        ("embed_resume", 0),
        ("shared_invitations WHERE revoked=0", 0),
        ("shared_invitations", 2),
        (
            "docs WHERE key='other:a' OR key='auth:registration_policy'",
            2,
        ),
    ] {
        let found = count(&f.app, &format!("SELECT COUNT(*) FROM {rows}")).await;
        assert_eq!(found, expected, "{rows}");
    }
    assert_eq!(count(&after.pool, PEOPLE).await, 1, "the account stays");
}
