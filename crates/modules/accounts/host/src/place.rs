//! Where the accounts are: beside everything else in the application database, or in a file of
//! their own. Finds them at every start, moves them once and copies them back.
//!
//! `docs/account-databases.md` has the whole procedure with what each crash leaves. In short:
//! the application database's marker decides, a commit there is the only turning point, and
//! nothing is ever replaced by an empty file. What is copied, and how it is compared, is
//! `webagent_accounts::account_database`.
use anyhow::{anyhow, bail, ensure, Context, Result};
use serde_json::{json, Value};
use sqlx::sqlite::{SqliteConnectOptions, SqliteConnection, SqliteJournalMode, SqliteSynchronous};
use sqlx::{ConnectOptions, Connection, SqlitePool};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use webagent_accounts::account_database::{self as database, Marker, APP_ACCOUNTS};
use webagent_accounts::{RecordCodec, Repository};
use webagent_host_core::AccountsPlace;
use webagent_platform::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use webagent_storage::accounts_cipher::AccountsCipher;
use webagent_storage::codec::Codec;
use webagent_storage::pool::{close_pool, connect_pool, APP_ACCOUNTS_DATABASE};

/// Whether a start moves accounts that are still in the application database. Off: the move
/// waits for a release of its own.
pub const MOVE_AT_START: bool = false;

/// Held while the place of the accounts is looked at or changed.
const MOVE_LOCK: &str = "user_accounts/move.lock";
/// Shared by every program that uses the accounts, taken alone to move them.
const USE_LOCK: &str = "user_accounts/use.lock";
/// How long a start waits for another program that is moving the accounts.
/// Shorter than the time a release gives a program to become healthy.
const MOVE_WAIT: Duration = Duration::from_secs(60);
/// Whoever moved the accounts keeps the use lock alone for a moment after its commit.
const USE_WAIT: Duration = Duration::from_secs(5);
/// A loop that stopped a moment ago still looks alive for ten seconds.
const LOOP_WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 15 });
/// Connections of a program that ended its use of the accounts close a moment later.
const CLOSE_WAIT: Duration = Duration::from_secs(if cfg!(test) { 2 } else { 10 });
const POLL: Duration = Duration::from_millis(250);

/// A point of the move or the way back where a test stops, as a crash would.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Copied,
    Compared,
    Renamed,
    Committed,
    BackCopied,
    BackCommitted,
}
/// Called at each [`Step`]; an error ends the work there.
pub type At<'a> = &'a (dyn Fn(Step) -> Result<()> + Send + Sync);

/// The usual [`At`]: goes on.
pub fn go_on(_: Step) -> Result<()> {
    Ok(())
}

/// The accounts as this process uses them.
pub struct Accounts {
    pub pool: SqlitePool,
    pub place: AccountsPlace,
    /// They are to be moved now: call [`move_out`] once their tables are up to date.
    pub to_move: Option<MoveLock>,
}

/// Exclusive right to change where the accounts are.
pub struct MoveLock {
    /// Held until it is dropped.
    _file: File,
}

fn lock_file(root: &Path, name: &str) -> Result<File> {
    let path = root.join(name);
    private_folder(path.parent().context("Lock without a folder")?)?;
    OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(&path)
        .with_context(|| format!("{} cannot be opened", path.display()))
}
fn private_folder(path: &Path) -> Result<()> {
    std::fs::create_dir_all(path)?;
    Ok(std::fs::set_permissions(
        path,
        std::fs::Permissions::from_mode(0o700),
    )?)
}

impl MoveLock {
    async fn take(root: &Path) -> Result<Self> {
        let file = lock_file(root, MOVE_LOCK)?;
        let until = tokio::time::Instant::now() + MOVE_WAIT;
        loop {
            match file.try_lock() {
                Ok(()) => return Ok(Self { _file: file }),
                Err(TryLockError::WouldBlock) if tokio::time::Instant::now() < until => {
                    tokio::time::sleep(POLL).await;
                }
                Err(TryLockError::WouldBlock) => bail!(
                    "Another program is still moving the accounts to their own file, which is \
                     not a fault. This one waited {} seconds and ends; start it again",
                    MOVE_WAIT.as_secs()
                ),
                Err(TryLockError::Error(error)) => return Err(error.into()),
            }
        }
    }
}

/// Says that this process uses the accounts, until the returned file is dropped.
async fn in_use(root: &Path) -> Result<Option<Arc<File>>> {
    let file = lock_file(root, USE_LOCK)?;
    let until = tokio::time::Instant::now() + USE_WAIT;
    loop {
        match file.try_lock_shared() {
            Ok(()) => return Ok(Some(Arc::new(file))),
            Err(TryLockError::WouldBlock) if tokio::time::Instant::now() < until => {
                tokio::time::sleep(POLL).await;
            }
            Err(TryLockError::WouldBlock) => {
                bail!("Another program is moving the accounts; start this one again afterwards")
            }
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
    }
}

/// Makes sure that no other program uses the accounts. A loop of an older version holds no lock,
/// but reports itself every two seconds; an older web program shows itself in no way, so the
/// one who starts the move has to have stopped it.
async fn alone(root: &Path, app: &SqlitePool) -> Result<File> {
    let file = lock_file(root, USE_LOCK)?;
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => bail!("Another program uses the accounts; stop it first"),
        Err(TryLockError::Error(error)) => return Err(error.into()),
    }
    let until = tokio::time::Instant::now() + LOOP_WAIT;
    loop {
        let alive: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM loop_members WHERE updated_at>unixepoch()-10)",
        )
        .fetch_one(app)
        .await?;
        if !alive {
            return Ok(file);
        }
        ensure!(
            tokio::time::Instant::now() < until,
            "An agent loop is running; stop it first"
        );
        tokio::time::sleep(POLL).await;
    }
}

fn now() -> Result<i64> {
    let since = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?;
    Ok(i64::try_from(since.as_secs())?)
}
fn database_file(root: &Path) -> PathBuf {
    root.join(APP_ACCOUNTS_DATABASE)
}
/// `path` with `end` after its whole name (`-wal`, `.moving`).
fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(end);
    name.into()
}
const COMPANIONS: [&str; 4] = ["", "-wal", "-shm", "-journal"];

/// One connection to a file that exists.
fn options(path: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .foreign_keys(true)
        .synchronous(SqliteSynchronous::Full)
        .busy_timeout(Duration::from_secs(5))
}
/// The same for the unfinished file: it never has a file beside it. What a stop leaves of it is
/// deleted, so it needs no way to undo.
async fn connect_moving(path: &Path) -> Result<SqliteConnection> {
    Ok(options(path)
        .journal_mode(SqliteJournalMode::Memory)
        .connect()
        .await?)
}
/// What the file at `path` says about itself. Changes nothing in a file with no log beside it,
/// whatever it is, and leaves no file beside it, also when it is refused. A log that is there is
/// written into the file, as every last connection does.
async fn described(path: &Path) -> Result<database::Description> {
    let mut file = options(path).connect().await?;
    let found = database::description(&mut file).await;
    let closed = file.close().await;
    let found = found?;
    closed?;
    Ok(found)
}
/// Refuses a file that is not complete by itself.
fn no_companions(path: &Path) -> Result<()> {
    for end in &COMPANIONS[1..] {
        ensure!(
            !beside(path, end).try_exists()?,
            "{}{end} is there although nothing uses it",
            path.display()
        );
    }
    Ok(())
}

/// Opens the accounts' file as its only user. SQLite lets a connection end the log only while no
/// other one is open, in this process or another; it first writes the log back into the file and
/// then deletes the files beside it. So afterwards every change is in this one file. Refuses when
/// another connection stays open: the file still decides then, and this can be done again.
async fn only_user(path: &Path) -> Result<SqliteConnection> {
    let mut file = options(path).busy_timeout(POLL).connect().await?;
    let until = tokio::time::Instant::now() + CLOSE_WAIT;
    loop {
        let mode: sqlx::Result<String> = sqlx::query_scalar("PRAGMA journal_mode=DELETE")
            .fetch_one(&mut file)
            .await;
        let found = match mode {
            Ok(mode) if mode == "delete" => return Ok(file),
            Ok(mode) => format!("its log is still in use: {mode}"),
            Err(error) => error.to_string(),
        };
        ensure!(
            tokio::time::Instant::now() < until,
            "{} is still open in another program ({found}). Stop every program of the app, then \
             do this again",
            path.display()
        );
        tokio::time::sleep(POLL).await;
    }
}

/// Gives a file that no longer counts another name. It is never deleted here: it holds account
/// records, and only a person decides that they are not needed. One file and one rename, so a
/// stop leaves it under the old name or the new one. Once a file has no log, [`only_user`] here
/// does not show that nobody has it open. On the way back the first [`only_user`] and the locks
/// have shown that; after a stop past the commit, the marker says that the file no longer counts.
async fn set_aside(root: &Path, file_id: &str) -> Result<()> {
    let path = database_file(root);
    only_user(&path).await?.close().await?;
    no_companions(&path)?;
    let aside = beside(&path, &format!(".aside-{}-{file_id}", now()?));
    std::fs::rename(&path, &aside)?;
    sync_folder(&path)?;
    tracing::warn!(file = %aside.display(), "An accounts file that is not in use was set aside");
    Ok(())
}
/// How many files of accounts were set aside. Each holds everybody's accounts as they were then.
pub fn files_set_aside(root: &Path) -> Result<usize> {
    let path = database_file(root);
    let folder = path.parent().context("File without a folder")?;
    let unreadable = || {
        format!(
            "The accounts' folder {} cannot be read. No account was changed; make it readable for the \
             app again",
            folder.display()
        )
    };
    if !folder.try_exists().with_context(unreadable)? {
        return Ok(0);
    }
    let mut count = 0;
    for entry in std::fs::read_dir(folder).with_context(unreadable)? {
        let name = entry.with_context(unreadable)?.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("app_accounts.db.aside-")
            && !COMPANIONS[1..].iter().any(|end| name.ends_with(end))
        {
            count += 1;
        }
    }
    Ok(count)
}
fn sync_folder(path: &Path) -> Result<()> {
    let folder = path.parent().context("File without a folder")?;
    Ok(webagent_platform::sync_dir(folder)?)
}

/// The first step of a start, before it opens the application database: waits while another
/// program moves the accounts. A move keeps every other writer out of that database for longer
/// than a connection waits, and opening it may write.
pub async fn starting(root: &Path) -> Result<MoveLock> {
    let aside = files_set_aside(root)?;
    if aside > 0 {
        tracing::warn!(
            files = aside,
            "Accounts files that were set aside still exist"
        );
    }
    MoveLock::take(root).await
}

/// Finds the accounts for a start that has [`starting`]'s `lock`. `move_now`: accounts still in
/// the application database are to be moved; the caller first brings their tables up to date
/// there ([`Accounts::to_move`]).
pub async fn find(
    root: &Path,
    app: &SqlitePool,
    codec: &Codec,
    lock: MoveLock,
    move_now: bool,
) -> Result<Accounts> {
    database::app_schema(app).await?;
    let marker = database::marker(app).await?;
    if let Marker::OwnFile(id) = marker {
        return own_file(root, app, codec, &id).await;
    }
    leftover(root, &marker, move_now).await?;
    let unknown = database::unknown_sign_in_keys(&mut *app.acquire().await?).await?;
    if unknown.rows > 0 {
        tracing::warn!(records = unknown.rows, forms = ?unknown.forms,
            "Unknown records are stored like sign-ins; the accounts cannot move with them");
    }
    let (place, to_move) = if move_now {
        (AccountsPlace::default(), Some(lock))
    } else {
        let place = AccountsPlace {
            cipher: None,
            in_use: in_use(root).await?,
        };
        (place, None)
    };
    Ok(Accounts {
        pool: app.clone(),
        place,
        to_move,
    })
}

/// The accounts are in the application database: a file of accounts may only be there when it
/// never counted, or no longer does. One that never counted is left alone until the next move.
async fn leftover(root: &Path, marker: &Marker, move_now: bool) -> Result<()> {
    let path = database_file(root);
    if !path.try_exists()? {
        return Ok(());
    }
    let found = described(&path).await.with_context(|| {
        format!(
            "{} cannot be read, and the application database does not say what it is",
            path.display()
        )
    })?;
    let copied_back = matches!(marker, Marker::CopiedBack(id) if *id == found.file_id);
    if !found.in_use && !copied_back && !move_now {
        return Ok(());
    }
    if copied_back || !found.in_use {
        return set_aside(root, &found.file_id).await;
    }
    bail!(
        "{} is in use, but the application database does not know it: probably an older copy of \
         app.db was put back. Either put back the app.db that belongs to this file, or move this \
         file away to go on with the older accounts in app.db",
        path.display()
    )
}

/// Opens the accounts' own file, which has to be the one with `id`.
pub(crate) async fn own_file(
    root: &Path,
    app: &SqlitePool,
    codec: &Codec,
    id: &str,
) -> Result<Accounts> {
    let path = database_file(root);
    let in_use = in_use(root).await?;
    // They may have been copied back before this process had its share. From here on nobody can.
    let marker = database::marker(app).await?;
    ensure!(
        matches!(&marker, Marker::OwnFile(now) if now == id),
        "The accounts were moved while this program started; start it again"
    );
    let opened = async {
        ensure!(path.try_exists()?, "The file is missing");
        // Before the pool, which would write into an empty file.
        let found = described(&path).await?;
        ensure!(
            found.file_id == id,
            "It is another file than the one in use"
        );
        let cipher = AccountsCipher::open(codec, APP_ACCOUNTS, &found.wrapped_key)?;
        let pool = connect_pool(&path, true, false).await?;
        if !found.in_use {
            database::mark_in_use(&pool).await?;
        }
        anyhow::Ok(Accounts {
            pool,
            place: AccountsPlace {
                cipher: Some(cipher),
                in_use,
            },
            to_move: None,
        })
    };
    opened.await.with_context(|| {
        format!(
            "The accounts in {} cannot be used. No account was changed. Stop the app and put this \
             very file back. A copy from a backup goes back only together with the db/app.db of the \
             same backup, after moving away the -wal and -shm of both old files: \
             docs/account-databases.md, \"Every later start\"",
            path.display()
        )
    })
}

/// Moves the accounts out of the application database, whose tables are up to date, into a file
/// of their own, and opens that. Until the commit at the end the old rows decide; after it, the
/// file does. A repeat after any crash starts again or goes on.
pub async fn move_out(
    root: &Path,
    app: &SqlitePool,
    codec: &Codec,
    lock: MoveLock,
    at: At<'_>,
) -> Result<Accounts> {
    let started = std::time::Instant::now();
    let alone = alone(root, app).await?;
    let path = database_file(root);
    let folder = path.parent().context("File without a folder")?;
    private_folder(folder)?;
    // What is not yet written back is in the log.
    let old_file = root.join("db/app.db");
    let log = std::fs::metadata(beside(&old_file, "-wal")).map_or(0, |log| log.len());
    let size = std::fs::metadata(&old_file)?.len().saturating_add(log);
    if let Some(free) = webagent_platform::free_space(folder)? {
        ensure!(
            free >= size.saturating_mul(2),
            "Too little space on the disk to move the accounts: {free} bytes are free, twice the \
             size of app.db ({size}) is needed"
        );
    }
    let moving = beside(&path, ".moving");
    for end in COMPANIONS {
        match std::fs::remove_file(beside(&moving, end)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    let file_id = uuid::Uuid::new_v4().simple().to_string();
    let (cipher, wrapped_key) = AccountsCipher::create(codec, APP_ACCOUNTS)?;
    // From here on nobody else can write in the application database.
    let mut old = app.begin_with("BEGIN IMMEDIATE").await?;

    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&moving)?;
    let mut file = connect_moving(&moving).await?;
    let mut new = file.begin().await?;
    database::describe(&mut new, &file_id, &wrapped_key).await?;
    let copied = database::copy_out(
        &mut old,
        &mut new,
        &|sealed| codec.unseal(sealed),
        &|value| cipher.seal(value),
    )
    .await?;
    new.commit().await?;
    file.close().await?;
    at(Step::Copied)?;

    // Read back from the file, with the key as a later start gets it.
    let mut file = connect_moving(&moving).await?;
    let written = database::description(&mut file).await?;
    let reopened = AccountsCipher::open(codec, APP_ACCOUNTS, &written.wrapped_key)?;
    database::compare(
        &mut old,
        &mut file,
        &|sealed| reopened.unseal(sealed),
        &copied,
    )
    .await?;
    file.close().await?;
    at(Step::Compared)?;

    // On the disk before app.db can say so: the content, the name and the folders. An old log
    // beside either name would be taken for this file's own.
    no_companions(&moving)?;
    no_companions(&path)?;
    File::open(&moving)?.sync_all()?;
    ensure!(!path.try_exists()?, "{} is there already", path.display());
    std::fs::rename(&moving, &path)?;
    sync_folder(&path)?;
    sync_folder(folder)?;
    webagent_platform::sync_dir(root)?;
    at(Step::Renamed)?;

    database::finish_move(&mut old, &file_id, &copied).await?;
    old.commit().await?;
    at(Step::Committed)?;
    tracing::info!(
        rows = %copied.counts(),
        seconds = started.elapsed().as_secs_f32(),
        "The accounts have a file of their own"
    );

    // The move lock stays until this process holds its share.
    drop(alone);
    let accounts = own_file(root, app, codec, &file_id).await;
    drop(lock);
    accounts
}

/// Both keys, without a storage handle.
struct Keys<'a> {
    app: &'a Codec,
    accounts: &'a AccountsCipher,
}
impl RecordCodec for Keys<'_> {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.accounts.seal(value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        self.accounts.unseal(value)
    }
    fn seal_app(&self, value: &Value) -> Result<Vec<u8>> {
        self.app.seal(value)
    }
    fn unseal_app(&self, value: &[u8]) -> Result<Value> {
        self.app.unseal(value)
    }
}

/// Copies the accounts back into the application database, with every other program stopped, so
/// that a version from before the move can start. `None`: they are there already.
pub async fn copy_back(
    root: &Path,
    app: &SqlitePool,
    codec: &Codec,
    now: i64,
    at: At<'_>,
) -> Result<Option<Value>> {
    let _lock = MoveLock::take(root).await?;
    database::app_schema(app).await?;
    let marker = database::marker(app).await?;
    let Marker::OwnFile(id) = marker else {
        // Perhaps stopped after its commit: the file is still to be set aside.
        leftover(root, &marker, false).await?;
        return Ok(None);
    };
    let Accounts { pool, place, .. } = own_file(root, app, codec, &id).await?;
    let cipher = place
        .cipher
        .as_ref()
        .ok_or_else(|| anyhow!("The accounts' key is missing"))?;
    // `own_file` took this process's share; only alone does it go on.
    let shared = place.in_use;
    drop(shared);
    let ready = async {
        let alone = alone(root, app).await?;
        // Before the first change; from here on nobody else writes into the file.
        let unknown = database::unknown_records(&mut *pool.acquire().await?).await?;
        ensure!(
            unknown.is_empty(),
            "The accounts' file holds what this version does not know: {}. Nothing was changed, \
             and the app can be started again as before. Go back with the newest version that \
             used this file; if that one stops here too, its lists in account_database.rs have \
             to be completed first",
            unknown.join(", ")
        );
        let keys = Keys {
            app: codec,
            accounts: cipher,
        };
        Repository::new(&pool, app, keys)
            .hand_over_mail(now)
            .await?;
        anyhow::Ok(alone)
    }
    .await;
    close_pool(&pool).await;
    let _alone = ready?;
    // Before anything is decided: from here on nobody has the file open.
    let path = database_file(root);
    let mut only = only_user(&path).await?;
    let mut file = only.begin().await?;
    let mut old = app.begin_with("BEGIN IMMEDIATE").await?;
    let sums = database::copy_back(
        &mut old,
        &mut file,
        &|sealed| cipher.unseal(sealed),
        &|sealed| codec.unseal(sealed),
        &|value| codec.seal(value),
        &id,
    )
    .await?;
    at(Step::BackCopied)?;
    old.commit().await?;
    at(Step::BackCommitted)?;
    file.rollback().await?;
    only.close().await?;
    set_aside(root, &id).await?;
    Ok(Some(sums.counts()))
}

/// The application database, for a command that writes beside the running app's files.
fn as_its_owner(root: &Path) -> Result<PathBuf> {
    let path = root.join("db/app.db");
    let owner = std::fs::metadata(&path)
        .with_context(|| format!("No application database in {}", root.display()))?
        .uid();
    // Files made by another user, such as the locks, would keep the app out.
    ensure!(
        webagent_platform::user_id().is_none_or(|user| user == owner),
        "Run this as the user the app runs as: the owner of {}",
        path.display()
    );
    Ok(path)
}

/// The operator command `--end-all-sign-ins`, for a backup that was put back, with every program
/// stopped: ends every sign-in, one-time link, invitation link and notification device. A repeat
/// finishes what a stop left. Returns how many records it ended.
pub async fn end_all_sign_ins(root: &Path) -> Result<u64> {
    let app = connect_pool(&as_its_owner(root)?, true, false).await?;
    let ended = async {
        let _lock = MoveLock::take(root).await?;
        database::app_schema(&app).await?;
        let _alone = alone(root, &app).await?;
        let mut ended = 0;
        if let Marker::OwnFile(id) = database::marker(&app).await? {
            let path = database_file(root);
            let own = async {
                let mut file = options(&path).connect().await?;
                let found = database::description(&mut file).await?;
                ensure!(
                    found.file_id == id,
                    "It is another file than the one in use"
                );
                let ended = database::end_sign_ins(&mut file, false).await?;
                file.close().await?;
                anyhow::Ok(ended)
            };
            ended += own
                .await
                .with_context(|| format!("The sign-ins in {} were not ended", path.display()))?;
        }
        // Old rows in the application database go too, wherever the accounts are.
        ended += database::end_sign_ins(&mut *app.acquire().await?, true).await?;
        anyhow::Ok(ended)
    }
    .await;
    close_pool(&app).await;
    ended
}

/// The operator command `--accounts-back`: opens what it needs and nothing else.
pub async fn run_copy_back(root: &Path) -> Result<Option<Value>> {
    let path = as_its_owner(root)?;
    let codec = Codec::open(root)?;
    let app = connect_pool(&path, true, false).await?;
    let done = copy_back(root, &app, &codec, now()?, &go_on).await;
    close_pool(&app).await;
    done
}

/// Says in the log, once and while the web program already serves, whether the accounts in the
/// application database could move: first how many records could not be read (numbers per table,
/// nothing of a record), then, when every one can, how a trial copy went. It changes nothing, and
/// an error only ends it.
pub fn look_before_move(app: SqlitePool, codec: Codec) {
    // Opening every record takes the processor, so not on the threads that answer requests.
    let runtime = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || runtime.block_on(look(&app, &codec)));
}

async fn look(app: &SqlitePool, codec: &Codec) {
    let counts = match unreadable_counts(app, codec).await {
        Ok(Some(counts)) => counts,
        Ok(None) => return,
        Err(error) => {
            tracing::warn!("The account records could not be counted: {error:#}");
            return;
        }
    };
    tracing::info!(%counts, "Account records looked through for the move");
    if counts["unopened"] != 0 || counts["unknown_sign_in_records"] != 0 {
        return;
    }
    let started = std::time::Instant::now();
    let tried = async {
        // It only reads, so others go on writing; what it sees is of one moment.
        let mut old = app.begin().await?;
        trial_copy(&mut old, codec).await?;
        old.rollback().await?;
        anyhow::Ok(())
    };
    match tried.await {
        Ok(()) => tracing::info!(
            seconds = started.elapsed().as_secs_f32(),
            "Trial copy of the accounts for the move: ok"
        ),
        Err(error) => tracing::warn!("Trial copy of the accounts for the move failed: {error:#}"),
    }
}

/// Copies and compares the accounts as [`move_out`] does, into a database in memory that is
/// dropped, with a key that is kept nowhere. `app` is in a transaction that only reads.
pub(crate) async fn trial_copy(app: &mut SqliteConnection, codec: &Codec) -> Result<()> {
    let (cipher, _) = AccountsCipher::create(codec, APP_ACCOUNTS)?;
    let mut file = "sqlite::memory:"
        .parse::<SqliteConnectOptions>()?
        .foreign_keys(true)
        .connect()
        .await?;
    let mut new = file.begin().await?;
    let copied = database::copy_out(app, &mut new, &|sealed| codec.unseal(sealed), &|value| {
        cipher.seal(value)
    })
    .await?;
    new.commit().await?;
    database::compare(app, &mut file, &|sealed| cipher.unseal(sealed), &copied).await?;
    file.close().await?;
    Ok(())
}

/// `None`: the accounts have moved.
pub(crate) async fn unreadable_counts(app: &SqlitePool, codec: &Codec) -> Result<Option<Value>> {
    let mut app = app.acquire().await?;
    if database::has_moved(&mut app).await? {
        return Ok(None);
    }
    let found = database::unreadable(&mut app, &|sealed| codec.unseal(sealed)).await?;
    let unknown = database::unknown_sign_in_keys(&mut app).await?;
    let unopened: u64 = found.iter().map(|table| table.unopened).sum();
    let tables: serde_json::Map<_, _> = found
        .iter()
        .map(|table| {
            let numbers = json!([table.rows, table.unopened]);
            (table.table.to_owned(), numbers)
        })
        .collect();
    Ok(Some(json!({
        "unopened": unopened,
        "unknown_sign_in_records": unknown.rows,
        "rows_and_unopened": tables,
    })))
}

/// The operator command `--accounts-check`, for a copy of a backup: what would stop the move, as
/// numbers per table, and which events without a chat would stay in `app.db`. After the move:
/// records of the accounts' file that would stop the way back because they are unknown; it opens
/// no value. Changes no record.
pub async fn run_check(root: &Path) -> Result<Value> {
    let path = root.join("db/app.db");
    ensure!(
        path.try_exists()?,
        "No application database in {}",
        root.display()
    );
    let mut app = options(&path).read_only(true).connect().await?;
    if database::has_moved(&mut app).await? {
        let id: String = sqlx::query_scalar("SELECT file_id FROM accounts_place WHERE id=1")
            .fetch_one(&mut app)
            .await?;
        app.close().await?;
        let path = database_file(root);
        let mut file = options(&path)
            .read_only(true)
            .connect()
            .await
            .with_context(|| format!("The accounts' file {} cannot be read", path.display()))?;
        ensure!(
            database::description(&mut file).await?.file_id == id,
            "{} is another file than the one in use",
            path.display()
        );
        let unknown = database::unknown_records(&mut file).await?;
        file.close().await?;
        return Ok(json!({"accounts_have_moved": true, "unknown_records": unknown}));
    }
    // Only now: opening the key makes a new one where there is none.
    let codec = Codec::open(root)?;
    let found = database::unreadable(&mut app, &|sealed| codec.unseal(sealed)).await?;
    let unknown = database::unknown_sign_in_keys(&mut app).await?;
    let stay = database::events_that_stay(&mut app).await?;
    app.close().await?;
    let tables: serde_json::Map<_, _> = found
        .iter()
        .map(|table| {
            let numbers = json!({"rows": table.rows, "unopened": table.unopened});
            (table.table.to_owned(), numbers)
        })
        .collect();
    let stay: serde_json::Map<_, _> = stay
        .into_iter()
        .map(|(kind, rows)| (kind, json!(rows)))
        .collect();
    Ok(
        json!({"tables": tables, "unknown_sign_in_records": unknown.rows,
        "unknown_forms": unknown.forms, "events_that_stay": stay}),
    )
}
