//! The accounts' own database file: which rows go there from the application database, how they
//! are copied and compared, and what the application database keeps about it.
//!
//! The files, locks and keys are `webagent_accounts_host::place`; `docs/account-databases.md`
//! describes the whole. Copying is the same both ways: every value is opened with the key of
//! the one side and sealed with the key of the other, and the comparison is over the opened
//! values, read back from what was written.
use crate::account_tokens::WITHOUT_VALUE;
use crate::{RecordCodec, Repository};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::query::Query;
use sqlx::sqlite::{Sqlite, SqliteArguments, SqliteRow};
use sqlx::{Connection, Row, SqliteConnection, SqlitePool, TypeInfo, ValueRef};
use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};

/// The ID of the app's own accounts. Every account belongs to this group today.
pub const APP_ACCOUNTS: &str = "app_accounts";

/// Rows read at once.
const PAGE: i64 = 500;

/// A table with account records.
struct Table {
    name: &'static str,
    /// The column with an encrypted value.
    sealed: Option<&'static str>,
    /// Which of its rows are account records.
    rows: &'static str,
    /// Its order, the same in both files.
    order: &'static str,
}
const fn table(name: &'static str, sealed: Option<&'static str>) -> Table {
    Table {
        name,
        sealed,
        rows: "1",
        order: "rowid",
    }
}

const DOCS: &str = "docs";
const EVENTS: &str = "events";
const MAIL: &str = "mail_stage";
const TOKENS: &str = "account_tokens";
const ACCOUNT_DOCS: &str = "key='admin' OR (key GLOB 'auth:*' AND key<>'auth:registration_policy')";
/// Makes the one list of account events, as names and as the condition for their rows.
macro_rules! account_events {
    ($first:literal $(, $kind:literal)* $(,)?) => {
        /// Every kind of event about accounts. The writer refuses any other, and the move, the way
        /// back, their comparisons and the refusing triggers take their rows from the same list.
        pub const EVENT_KINDS: &[&str] = &[$first $(, $kind)*];
        const ACCOUNT_EVENTS: &str =
            concat!("session_id='' AND kind IN ('", $first, "'" $(, ",'", $kind, "'")*, ")");
    };
}
account_events!(
    "account_created",
    "account_access_changed",
    "tier_changed",
    "profile_updated",
    "password_changed",
    "password_reset",
    "email_verified",
    "email_removed",
    "email_shown",
    "account_upgraded",
    "guest_expired",
    "guest_chats_expired",
    "guest_archives_expired",
    "guest_archive_deleted",
    "guest_expiry_dry_run",
    "passkey_added",
    "passkey_removed",
    "authenticator_enabled",
    "authenticator_disabled",
    "recovery_codes_replaced",
    "second_factors_removed",
    "second_factors_removed_by_administrator",
    "second_factors_removed_by_reset",
);

/// Every table with account records; a table comes after the one it refers to.
const TABLES: [Table; 15] = [
    table("user_accounts", Some("value")),
    table("user_profiles", Some("value")),
    table("account_instance", None),
    table(TOKENS, Some("value")),
    table("account_factors", Some("value")),
    table("account_passkeys", Some("value")),
    table("auth_ceremonies", None),
    table("password_reset_requests", None),
    table("guest_details", Some("value")),
    table("mail_stage", Some("content")),
    Table {
        order: "user_id",
        ..table("account_tiers", None)
    },
    table("tier_changes", None),
    table("tier_change_counter", None),
    Table {
        rows: ACCOUNT_DOCS,
        ..table(DOCS, Some("value"))
    },
    Table {
        rows: ACCOUNT_EVENTS,
        ..table(EVENTS, Some("payload"))
    },
];
/// Tables whose numbers are never given twice (`AUTOINCREMENT`).
const NUMBERED: [&str; 3] = ["account_instance", "mail_stage", EVENTS];
/// Tables with rows of one person, in the order they are removed.
const OF_PERSON: [&str; 9] = [
    "user_profiles",
    "account_tokens",
    "account_factors",
    "account_passkeys",
    "auth_ceremonies",
    "account_tiers",
    "mail_stage",
    "account_instance",
    "user_accounts",
];

/// Opens or seals one value; the two keys differ.
pub type Open<'a> = &'a (dyn Fn(&[u8]) -> Result<Value> + Send + Sync);
pub type Seal<'a> = &'a (dyn Fn(&Value) -> Result<Vec<u8>> + Send + Sync);

/// Where the accounts are, as the application database says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Marker {
    /// Never moved: they are in the application database.
    None,
    /// In the file with this ID.
    OwnFile(String),
    /// They were in the file with this ID and are back in the application database.
    CopiedBack(String),
}

/// What the application database keeps: the index of accounts and the marker.
pub async fn app_schema(app: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS account_index(user_id TEXT PRIMARY KEY,
            accounts_id TEXT NOT NULL) WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS accounts_place(id INTEGER PRIMARY KEY CHECK(id=1),
            state TEXT NOT NULL CHECK(state IN ('own_file','copied_back')),
            file_id TEXT NOT NULL,rows TEXT NOT NULL,at INTEGER NOT NULL);",
    )
    .execute(app)
    .await?;
    Ok(())
}

/// Needs [`app_schema`].
pub async fn marker(app: &SqlitePool) -> Result<Marker> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT state,file_id FROM accounts_place WHERE id=1")
            .fetch_optional(app)
            .await?;
    Ok(match row {
        None => Marker::None,
        Some((state, file)) if state == "own_file" => Marker::OwnFile(file),
        Some((_, file)) => Marker::CopiedBack(file),
    })
}

async fn mark(app: &mut SqliteConnection, state: &str, file_id: &str, sums: &Sums) -> Result<()> {
    sqlx::query(
        "INSERT INTO accounts_place(id,state,file_id,rows,at) VALUES(1,?,?,?,unixepoch())
        ON CONFLICT(id) DO UPDATE SET state=excluded.state,file_id=excluded.file_id,
            rows=excluded.rows,at=excluded.at",
    )
    .bind(state)
    .bind(file_id)
    .bind(sums.counts().to_string())
    .execute(app)
    .await?;
    Ok(())
}

/// How many rows each table has and the digest of their opened content.
#[derive(Debug, PartialEq, Eq)]
pub struct Sums(Vec<(&'static str, i64, [u8; 32])>);
impl Sums {
    /// Rows per table, for the marker and the log; nothing of their content.
    #[must_use]
    pub fn counts(&self) -> Value {
        self.0
            .iter()
            .map(|(name, rows, _)| ((*name).to_owned(), json!(rows)))
            .collect::<serde_json::Map<_, _>>()
            .into()
    }
    /// The first table that differs is named, never a record.
    fn same_as(&self, other: &Self) -> Result<()> {
        ensure!(self.0.len() == other.0.len(), "Account tables are missing");
        for (one, two) in self.0.iter().zip(&other.0) {
            ensure!(
                one == two,
                "The copied accounts differ in {}: {} and {} rows",
                one.0,
                one.1,
                two.1
            );
        }
        Ok(())
    }
}

enum Cell {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}
impl Cell {
    fn read(row: &SqliteRow, at: usize) -> Result<Self> {
        let kind = {
            let raw = row.try_get_raw(at)?;
            if raw.is_null() {
                return Ok(Self::Null);
            }
            raw.type_info().name().to_owned()
        };
        Ok(match kind.as_str() {
            "INTEGER" => Self::Integer(row.try_get_unchecked(at)?),
            "REAL" => Self::Real(row.try_get_unchecked(at)?),
            "TEXT" => Self::Text(row.try_get_unchecked(at)?),
            "BLOB" => Self::Blob(row.try_get_unchecked(at)?),
            other => bail!("Unknown kind of value: {other}"),
        })
    }
    fn bind<'q>(
        &self,
        query: Query<'q, Sqlite, SqliteArguments<'q>>,
    ) -> Query<'q, Sqlite, SqliteArguments<'q>> {
        match self {
            Self::Null => query.bind(None::<i64>),
            Self::Integer(value) => query.bind(*value),
            Self::Real(value) => query.bind(*value),
            Self::Text(value) => query.bind(value.clone()),
            Self::Blob(value) => query.bind(value.clone()),
        }
    }
    fn digest(&self, sum: &mut Sha256) {
        let mut add = |kind: u8, bytes: &[u8]| {
            sum.update([kind]);
            sum.update((bytes.len() as u64).to_be_bytes());
            sum.update(bytes);
        };
        match self {
            Self::Null => add(0, &[]),
            Self::Integer(value) => add(1, &value.to_be_bytes()),
            Self::Real(value) => add(2, &value.to_bits().to_be_bytes()),
            Self::Text(value) => add(3, value.as_bytes()),
            Self::Blob(value) => add(4, value),
        }
    }
}

async fn columns(db: &mut SqliteConnection, table: &Table) -> Result<Vec<String>> {
    let columns: Vec<String> =
        sqlx::query_scalar("SELECT name FROM pragma_table_info(?) ORDER BY cid")
            .bind(table.name)
            .fetch_all(db)
            .await?;
    ensure!(!columns.is_empty(), "Table {} is missing", table.name);
    Ok(columns)
}

/// Where a copy goes.
struct Target<'a> {
    db: &'a mut SqliteConnection,
    seal: Seal<'a>,
    /// Numbers of events that may be used again; every other event gets a new one. `None`: all
    /// keep theirs.
    known_events: Option<HashSet<i64>>,
}

/// Reads every account record of `from`, writes it to `target` when there is one, and returns
/// what it read. The numbers of events are not part of the digest when `any_number`.
async fn pass(
    from: &mut SqliteConnection,
    open: Open<'_>,
    mut target: Option<Target<'_>>,
    any_number: bool,
) -> Result<Sums> {
    let mut sums = Vec::with_capacity(TABLES.len());
    for table in &TABLES {
        sums.push(pass_table(from, table, open, target.as_mut(), any_number).await?);
    }
    Ok(Sums(sums))
}

/// [`pass`] for one table.
async fn pass_table(
    from: &mut SqliteConnection,
    table: &Table,
    open: Open<'_>,
    mut target: Option<&mut Target<'_>>,
    any_number: bool,
) -> Result<(&'static str, i64, [u8; 32])> {
    let columns = columns(from, table).await?;
    let place = |name: &str| columns.iter().position(|column| column == name);
    let sealed = table
        .sealed
        .map(|name| place(name).with_context(|| format!("Table {} has no {name}", table.name)))
        .transpose()?;
    let number = place("seq").filter(|_| table.name == EVENTS);
    // Nobody sends a failed mail any more, and it may be one that cannot be opened.
    let status = place("status").filter(|_| table.name == MAIL);
    let purpose = place("purpose").filter(|_| table.name == TOKENS);
    let names = columns
        .iter()
        .map(|column| format!("\"{column}\""))
        .collect::<Vec<_>>()
        .join(",");
    // Each page goes on after the last row of the one before, so a large table is read once.
    let read = format!(
        "SELECT {names},{order} FROM {} WHERE ({}) AND {order}>? ORDER BY {order} LIMIT {PAGE}",
        table.name,
        table.rows,
        order = table.order
    );
    let write = format!(
        "INSERT INTO {}({names}) VALUES({})",
        table.name,
        vec!["?"; columns.len()].join(",")
    );
    let mut last = if table.order == "rowid" {
        Cell::Integer(i64::MIN)
    } else {
        Cell::Text(String::new())
    };
    let (mut rows, mut sum) = (0_i64, Sha256::new());
    loop {
        let page = last.bind(sqlx::query(&read)).fetch_all(&mut *from).await?;
        for row in &page {
            let failed = status
                .map(|at| Ok::<_, anyhow::Error>(row.try_get::<&str, _>(at)? == "failed"))
                .transpose()?
                .unwrap_or(false);
            let may_be_empty = purpose
                .map(|at| row.try_get::<&str, _>(at))
                .transpose()?
                .is_some_and(|purpose| WITHOUT_VALUE.contains(&purpose));
            let mut insert = sqlx::query(&write);
            for at in 0..columns.len() {
                let mut cell = Cell::read(row, at)?;
                let mut written = None;
                if sealed == Some(at) && failed {
                    cell = Cell::Null;
                }
                // Such an empty value goes along as it is; any other one stops here.
                let empty = may_be_empty && matches!(&cell, Cell::Blob(bytes) if bytes.is_empty());
                if let (true, Cell::Blob(bytes)) = (sealed == Some(at) && !empty, &cell) {
                    let value = open(bytes)
                        .with_context(|| format!("A record in {} cannot be opened", table.name))?;
                    if let Some(target) = &target {
                        written = Some(Cell::Blob((target.seal)(&value)?));
                    }
                    cell = Cell::Blob(serde_json::to_vec(&value)?);
                }
                if !(any_number && number == Some(at)) {
                    cell.digest(&mut sum);
                }
                if let (Some(target), true, Cell::Integer(seq)) =
                    (&target, number == Some(at), &cell)
                {
                    let known = target.known_events.as_ref();
                    if known.is_some_and(|known| !known.contains(seq)) {
                        cell = Cell::Null;
                    }
                }
                insert = written.unwrap_or(cell).bind(insert);
            }
            if let Some(target) = &mut target {
                insert.execute(&mut *target.db).await?;
            }
        }
        rows += i64::try_from(page.len())?;
        match page.last() {
            Some(row) if i64::try_from(page.len())? == PAGE => {
                last = Cell::read(row, columns.len())?;
            }
            _ => break,
        }
    }
    Ok((table.name, rows, sum.finalize().into()))
}

/// What [`unreadable`] finds in one table.
pub struct Unreadable {
    pub table: &'static str,
    pub rows: i64,
    /// Rows whose value cannot be opened: each would stop the move.
    pub unopened: u64,
}

/// Looks for what would stop the move of the accounts in `app`; it writes nothing.
pub async fn unreadable(app: &mut SqliteConnection, open: Open<'_>) -> Result<Vec<Unreadable>> {
    let mut found = Vec::with_capacity(TABLES.len());
    for table in &TABLES {
        let unopened = AtomicU64::new(0);
        let count = |sealed: &[u8]| -> Result<Value> {
            Ok(open(sealed).unwrap_or_else(|_| {
                unopened.fetch_add(1, Ordering::Relaxed);
                Value::Null
            }))
        };
        let (name, rows, _) = pass_table(app, table, &count, None, false).await?;
        found.push(Unreadable {
            table: name,
            rows,
            unopened: unopened.load(Ordering::Relaxed),
        });
    }
    Ok(found)
}

/// `docs` keys that start like a sign-in record's but are none.
pub struct UnknownKeys {
    pub rows: usize,
    /// At most ten different forms. Letters are shown as `a`, digits as `9`, so nothing of a key
    /// is told.
    pub forms: Vec<String>,
}

/// Looks for keys that start with `auth:` but do not go on with the digest of a token.
pub async fn unknown_sign_in_keys(app: &mut SqliteConnection) -> Result<UnknownKeys> {
    let keys: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT key FROM docs WHERE ({ACCOUNT_DOCS}) AND key<>'admin'
        AND (length(key)<>69 OR substr(key,6) GLOB '*[^0-9a-f]*')"
    ))
    .fetch_all(app)
    .await?;
    Ok(UnknownKeys {
        rows: keys.len(),
        forms: forms(&keys),
    })
}

/// At most ten different forms of `keys`: letters as `a`, digits as `9`, so nothing of a key is
/// told.
fn forms(keys: &[String]) -> Vec<String> {
    let all: BTreeSet<String> = keys
        .iter()
        .map(|key| {
            let (start, rest) = match key.strip_prefix("auth:") {
                Some(rest) => ("auth:", rest),
                None => ("", key.as_str()),
            };
            let form = rest.chars().take(80).map(|letter| match letter {
                '0'..='9' => '9',
                ':' | '_' | '-' | '.' => letter,
                _ => 'a',
            });
            format!("{start}{}", form.collect::<String>())
        })
        .collect();
    all.into_iter().take(10).collect()
}

/// What the accounts' file holds that the copy and its comparison would both pass over, so that
/// it would get lost without an error: a table that is not in [`TABLES`], `docs` records and
/// events that are not about accounts.
pub async fn unknown_records(file: &mut SqliteConnection) -> Result<Vec<String>> {
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT name FROM sqlite_master WHERE type='table' AND name NOT GLOB 'sqlite_*'
        AND name<>'accounts_file' ORDER BY name",
    )
    .fetch_all(&mut *file)
    .await?;
    let mut unknown: Vec<String> = tables
        .iter()
        .filter(|name| TABLES.iter().all(|table| table.name != name.as_str()))
        .map(|name| format!("table {name}"))
        .collect();
    let keys: Vec<String> = sqlx::query_scalar(&format!(
        "SELECT key FROM {DOCS} WHERE ({ACCOUNT_DOCS}) IS NOT 1"
    ))
    .fetch_all(&mut *file)
    .await?;
    if !keys.is_empty() {
        let forms = forms(&keys).join(", ");
        unknown.push(format!("{} records in {DOCS} like {forms}", keys.len()));
    }
    for (kind, rows) in other_events(file, "1").await? {
        unknown.push(format!("event {kind} ({rows})"));
    }
    Ok(unknown)
}

/// The events of `rows` that are not about accounts: each kind, and how many.
async fn other_events(db: &mut SqliteConnection, rows: &str) -> Result<Vec<(String, i64)>> {
    Ok(sqlx::query_as(&format!(
        "SELECT COALESCE(kind,''),COUNT(*) FROM {EVENTS}
        WHERE ({rows}) AND ({ACCOUNT_EVENTS}) IS NOT 1 GROUP BY 1 ORDER BY 1"
    ))
    .fetch_all(db)
    .await?)
}

/// The events of `app` that belong to no chat and that the move leaves there.
pub async fn events_that_stay(app: &mut SqliteConnection) -> Result<Vec<(String, i64)>> {
    other_events(app, "session_id=''").await
}

/// The highest number each table of [`NUMBERED`] ever gave.
async fn numbers(db: &mut SqliteConnection) -> Result<Vec<(&'static str, i64)>> {
    let mut found = Vec::new();
    for name in NUMBERED {
        let newest: Option<i64> =
            sqlx::query_scalar("SELECT max(seq) FROM sqlite_sequence WHERE name=?")
                .bind(name)
                .fetch_one(&mut *db)
                .await?;
        found.push((name, newest.unwrap_or(0)));
    }
    Ok(found)
}
async fn set_number(db: &mut SqliteConnection, name: &str, newest: i64) -> Result<()> {
    sqlx::query("DELETE FROM sqlite_sequence WHERE name=?")
        .bind(name)
        .execute(&mut *db)
        .await?;
    sqlx::query("INSERT INTO sqlite_sequence(name,seq) VALUES(?,?)")
        .bind(name)
        .bind(newest)
        .execute(db)
        .await?;
    Ok(())
}

/// Makes the tables of `app` in the empty file `file`, with their indexes and as they are now.
/// Triggers are made by the ordinary start of the accounts, so none runs during the copy.
async fn copy_schema(app: &mut SqliteConnection, file: &mut SqliteConnection) -> Result<()> {
    for table in &TABLES {
        let texts: Vec<String> = sqlx::query_scalar(
            "SELECT sql FROM sqlite_master WHERE tbl_name=? AND type IN ('table','index')
            AND sql IS NOT NULL ORDER BY type='index',name",
        )
        .bind(table.name)
        .fetch_all(&mut *app)
        .await?;
        ensure!(!texts.is_empty(), "Table {} is missing", table.name);
        for text in texts {
            sqlx::raw_sql(&text).execute(&mut *file).await?;
        }
    }
    Ok(())
}

/// Copies every account record of `app` into the empty file `file`; both are in a transaction
/// of the caller. Compare afterwards with [`compare`].
pub async fn copy_out(
    app: &mut SqliteConnection,
    file: &mut SqliteConnection,
    open: Open<'_>,
    seal: Seal<'_>,
) -> Result<Sums> {
    let unknown = unknown_sign_in_keys(app).await?;
    ensure!(
        unknown.rows == 0,
        "{} unknown records are stored like sign-ins, so the accounts cannot move: {}",
        unknown.rows,
        unknown.forms.join(", ")
    );
    copy_schema(app, file).await?;
    let target = Target {
        db: &mut *file,
        seal,
        known_events: None,
    };
    let sums = pass(app, open, Some(target), false).await?;
    for (name, newest) in numbers(app).await? {
        set_number(file, name, newest).await?;
    }
    Ok(sums)
}

/// Reads `file` back and refuses any difference from what [`copy_out`] read in `app`.
pub async fn compare(
    app: &mut SqliteConnection,
    file: &mut SqliteConnection,
    open: Open<'_>,
    copied: &Sums,
) -> Result<()> {
    let health: String = sqlx::query_scalar("PRAGMA integrity_check(1)")
        .fetch_one(&mut *file)
        .await?;
    ensure!(health == "ok", "The new accounts file is damaged");
    let loose = sqlx::query("PRAGMA foreign_key_check")
        .fetch_all(&mut *file)
        .await?;
    ensure!(loose.is_empty(), "Account records without an account");
    copied.same_as(&pass(file, open, None, false).await?)?;
    ensure!(
        numbers(app).await? == numbers(file).await?,
        "The copied accounts would give numbers twice"
    );
    Ok(())
}

/// The names of the refusing triggers with what they refuse.
fn guards() -> impl Iterator<Item = (String, String)> {
    TABLES.iter().flat_map(|table| {
        let mut rows = table.rows.to_owned();
        for column in match table.name {
            DOCS => &["key"][..],
            EVENTS => &["session_id", "kind"],
            _ => &[],
        } {
            rows = rows.replace(column, &format!("NEW.{column}"));
        }
        ["INSERT", "UPDATE"].map(|change| {
            let name = format!("moved_{}_{}", table.name, change.to_lowercase());
            let text = format!(
                "CREATE TRIGGER {name} BEFORE {change} ON {} WHEN {rows}
                BEGIN SELECT RAISE(ABORT,'The accounts have a file of their own'); END",
                table.name
            );
            (name, text)
        })
    })
}

/// In the transaction that makes the new file decide: the index, the end of the old sign-ins, the
/// refusal of new and changed old rows (removing stays possible, for deleted accounts) and the
/// marker.
pub async fn finish_move(app: &mut SqliteConnection, file_id: &str, sums: &Sums) -> Result<()> {
    sqlx::query("DELETE FROM account_index")
        .execute(&mut *app)
        .await?;
    sqlx::query(
        "INSERT INTO account_index(user_id,accounts_id) SELECT user_id,? FROM user_accounts",
    )
    .bind(APP_ACCOUNTS)
    .execute(&mut *app)
    .await?;
    // Else an old copy could let someone in who signed out or was blocked since the move.
    sqlx::query(&format!(
        "DELETE FROM docs WHERE ({ACCOUNT_DOCS}) AND key<>'admin'"
    ))
    .execute(&mut *app)
    .await?;
    for (name, text) in guards() {
        sqlx::raw_sql(&format!("DROP TRIGGER IF EXISTS {name}; {text}"))
            .execute(&mut *app)
            .await?;
    }
    mark(app, "own_file", file_id, sums).await
}

/// Puts the accounts of `file` in the place of the old rows in `app` and marks them copied
/// back. `app` is in the caller's write transaction, `file` in one that only reads.
pub async fn copy_back(
    app: &mut SqliteConnection,
    file: &mut SqliteConnection,
    open_file: Open<'_>,
    open_app: Open<'_>,
    seal: Seal<'_>,
    file_id: &str,
) -> Result<Sums> {
    // Again, now that nobody else has the file open: this copy depends on it.
    let unknown = unknown_records(file).await?;
    ensure!(
        unknown.is_empty(),
        "The accounts' file holds what this version does not know: {}. No account was copied back",
        unknown.join(", ")
    );
    for (name, _) in guards() {
        sqlx::raw_sql(&format!("DROP TRIGGER IF EXISTS {name}"))
            .execute(&mut *app)
            .await?;
    }
    // The tables' own triggers would number the accounts anew and give old events today's time.
    let mut triggers: Vec<(String, String)> = Vec::new();
    for table in TABLES.iter().filter(|table| table.name != DOCS) {
        triggers.extend(
            sqlx::query_as::<_, (String, String)>(
                "SELECT name,sql FROM sqlite_master WHERE type='trigger' AND tbl_name=?",
            )
            .bind(table.name)
            .fetch_all(&mut *app)
            .await?,
        );
    }
    for (name, _) in &triggers {
        sqlx::raw_sql(&format!("DROP TRIGGER \"{name}\""))
            .execute(&mut *app)
            .await?;
    }
    // Both files went on counting events after the move, so only the old ones keep their number.
    let known: Vec<i64> =
        sqlx::query_scalar(&format!("SELECT seq FROM {EVENTS} WHERE {ACCOUNT_EVENTS}"))
            .fetch_all(&mut *app)
            .await?;
    for table in TABLES.iter().rev() {
        sqlx::query(&format!("DELETE FROM {} WHERE {}", table.name, table.rows))
            .execute(&mut *app)
            .await?;
    }
    let before = numbers(app).await?;
    let target = Target {
        db: &mut *app,
        seal,
        known_events: Some(known.into_iter().collect()),
    };
    let sums = pass(file, open_file, Some(target), true).await?;
    for ((name, old), (_, new)) in before.into_iter().zip(numbers(file).await?) {
        // Events number themselves on, from the application database's own newest.
        if name != EVENTS {
            set_number(app, name, old.max(new)).await?;
        }
    }
    keep_newest_change(app).await?;
    sums.same_as(&pass(app, open_app, None, true).await?)?;
    for (_, text) in &triggers {
        sqlx::raw_sql(text).execute(&mut *app).await?;
    }
    mark(app, "copied_back", file_id, &sums).await?;
    Ok(sums)
}

/// Programs from before the counter had its own table number tier changes from billing's record.
async fn keep_newest_change(app: &mut SqliteConnection) -> Result<()> {
    let there: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('billing_link') WHERE name='newest_change')",
    )
    .fetch_one(&mut *app)
    .await?;
    if there {
        sqlx::query(
            "UPDATE billing_link SET newest_change=max(newest_change,
                (SELECT newest FROM tier_change_counter WHERE id=1)) WHERE id=1",
        )
        .execute(app)
        .await?;
    }
    Ok(())
}

/// The description a file of accounts carries about itself.
pub struct Description {
    pub file_id: String,
    /// False until the application database says that this file decides.
    pub in_use: bool,
    pub wrapped_key: Vec<u8>,
}

/// Writes the description of a new file.
pub async fn describe(
    file: &mut SqliteConnection,
    file_id: &str,
    wrapped_key: &[u8],
) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE accounts_file(id INTEGER PRIMARY KEY CHECK(id=1),accounts_id TEXT NOT NULL,
            file_id TEXT NOT NULL,state TEXT NOT NULL CHECK(state IN ('copied','in_use')),
            wrapped_key BLOB NOT NULL,created_at INTEGER NOT NULL)",
    )
    .execute(&mut *file)
    .await?;
    sqlx::query("INSERT INTO accounts_file VALUES(1,?,?,'copied',?,unixepoch())")
        .bind(APP_ACCOUNTS)
        .bind(file_id)
        .bind(wrapped_key)
        .execute(file)
        .await?;
    Ok(())
}

/// The description of `file`. An error when it is not a complete file of the app's accounts:
/// the ordinary start would otherwise add a missing table, empty.
pub async fn description(file: &mut SqliteConnection) -> Result<Description> {
    let row = sqlx::query("SELECT * FROM accounts_file WHERE id=1")
        .fetch_one(&mut *file)
        .await?;
    ensure!(
        row.try_get::<&str, _>("accounts_id")? == APP_ACCOUNTS,
        "The file holds another group's accounts"
    );
    for table in &TABLES {
        columns(file, table).await?;
    }
    Ok(Description {
        file_id: row.try_get("file_id")?,
        in_use: row.try_get::<&str, _>("state")? == "in_use",
        wrapped_key: row.try_get("wrapped_key")?,
    })
}

/// The application database decided for this file.
pub async fn mark_in_use(file: &SqlitePool) -> Result<()> {
    sqlx::query("UPDATE accounts_file SET state='in_use' WHERE id=1 AND state='copied'")
        .execute(file)
        .await?;
    Ok(())
}

/// Whether the accounts of `app` have their own file; also for a database from before the marker.
pub async fn has_moved(app: &mut SqliteConnection) -> Result<bool> {
    let marked: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='accounts_place')",
    )
    .fetch_one(&mut *app)
    .await?;
    Ok(marked && in_own_file(app).await?)
}

async fn in_own_file(app: &mut SqliteConnection) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM accounts_place WHERE id=1 AND state='own_file')",
    )
    .fetch_one(app)
    .await?)
}

/// Removes `id` from the index and, while the accounts have their own file, its old rows.
async fn forget(app: &mut SqliteConnection, id: &str) -> Result<()> {
    if in_own_file(app).await? {
        for table in OF_PERSON {
            sqlx::query(&format!("DELETE FROM {table} WHERE user_id=?"))
                .bind(id)
                .execute(&mut *app)
                .await?;
        }
    }
    sqlx::query("DELETE FROM account_index WHERE user_id=?")
        .bind(id)
        .execute(app)
        .await?;
    Ok(())
}

/// What lets someone in, or was sent to do so, in every database that holds accounts.
const SIGN_INS: [(&str, &str); 3] = [
    (
        DOCS,
        "key GLOB 'auth:*' AND key<>'auth:registration_policy'",
    ),
    ("account_tokens", "1"),
    ("auth_ceremonies", "1"),
];
/// The same in the application database only: website widgets, event readers, and notification
/// devices with their messages and the key they were made for.
const APP_SIGN_INS: [(&str, &str); 4] = [
    (
        DOCS,
        "key GLOB 'embed:credential:*' OR key GLOB 'embed:challenge:*'
            OR key GLOB 'embed:resume:*' OR key GLOB 'notification_reader:*' OR key='push_server_key'",
    ),
    ("embed_resume", "1"),
    ("push_device", "1"),
    ("push_job", "1"),
];

/// Ends every sign-in stored in `db`; `app`: it is the application database, whose open
/// invitation links to shared chats are withdrawn too. Returns how many records it ended.
pub async fn end_sign_ins(db: &mut SqliteConnection, app: bool) -> Result<u64> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let mut ended = 0;
    for (table, rows) in SIGN_INS.iter().chain(APP_SIGN_INS.iter().filter(|_| app)) {
        if is_there(&mut tx, table).await? {
            ended += sqlx::query(&format!("DELETE FROM {table} WHERE {rows}"))
                .execute(&mut *tx)
                .await?
                .rows_affected();
        }
    }
    if app && is_there(&mut tx, "shared_invitations").await? {
        ended += sqlx::query("UPDATE shared_invitations SET revoked=1 WHERE revoked=0")
            .execute(&mut *tx)
            .await?
            .rows_affected();
    }
    tx.commit().await?;
    Ok(ended)
}

/// A backup from before `table` was made has nothing to end there.
async fn is_there(db: &mut SqliteConnection, table: &str) -> Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
    )
    .bind(table)
    .fetch_one(db)
    .await?)
}

// The index is written after the account and removed after it, each in a transaction of its
// own: no transaction covers both files. What a crash leaves between them, the next start puts
// right ([`Repository::repair_index`]), so a failure here is logged and changes no answer.
impl<C: RecordCodec> Repository<'_, C> {
    /// Adds the stored account `id` to the index.
    pub async fn index_account(&self, id: &str) {
        let added =
            sqlx::query("INSERT OR IGNORE INTO account_index(user_id,accounts_id) VALUES(?,?)")
                .bind(id)
                .bind(APP_ACCOUNTS)
                .execute(self.app_pool)
                .await;
        if let Err(error) = added {
            tracing::warn!(%error, "A new account is not in the index until the next start");
        }
    }

    /// Removes the deleted account `id` from the index, with its old rows.
    pub(crate) async fn forget_account(&self, id: &str) {
        let removed: Result<()> = async {
            let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
            forget(&mut tx, id).await?;
            Ok(tx.commit().await?)
        }
        .await;
        if let Err(error) = removed {
            tracing::warn!(%error, "A deleted account's old rows stay until the next start");
        }
    }

    /// Removes the old copies of details that ended before `cutoff`: what has an end ends in
    /// both places.
    pub(crate) async fn end_old_details(&self, cutoff: i64) -> Result<()> {
        let mut db = self.app_pool.acquire().await?;
        if in_own_file(&mut db).await? {
            sqlx::query("DELETE FROM guest_details WHERE at<?")
                .bind(cutoff)
                .execute(&mut *db)
                .await?;
        }
        Ok(())
    }

    /// At every start: adds the accounts missing in the index, and removes old rows of accounts
    /// deleted since the move. An entry without an account gives no access; it is only counted.
    pub async fn repair_index(&self) -> Result<()> {
        let accounts: HashSet<String> = sqlx::query_scalar("SELECT user_id FROM user_accounts")
            .fetch_all(self.accounts)
            .await?
            .into_iter()
            .collect();
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        let indexed: HashSet<String> = sqlx::query_scalar("SELECT user_id FROM account_index")
            .fetch_all(&mut *tx)
            .await?
            .into_iter()
            .collect();
        for id in accounts.difference(&indexed) {
            sqlx::query("INSERT INTO account_index(user_id,accounts_id) VALUES(?,?)")
                .bind(id)
                .bind(APP_ACCOUNTS)
                .execute(&mut *tx)
                .await?;
        }
        if in_own_file(&mut tx).await? {
            let old: Vec<String> = sqlx::query_scalar("SELECT user_id FROM user_accounts")
                .fetch_all(&mut *tx)
                .await?;
            // Never on the word of a file without accounts: there is always an administrator.
            ensure!(
                old.is_empty() || !accounts.is_empty(),
                "The accounts file has no accounts"
            );
            for id in old.iter().filter(|id| !accounts.contains(*id)) {
                forget(&mut tx, id).await?;
            }
        }
        tx.commit().await?;
        let without = indexed.difference(&accounts).count();
        if without > 0 {
            tracing::warn!(entries = without, "Index entries without an account");
        }
        Ok(())
    }
}
