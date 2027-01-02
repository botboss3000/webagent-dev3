//! Where the accounts are: in a file of their own beside the application database. Finds it at
//! every start and makes it for a new installation.
//!
//! `docs/account-databases.md` has the whole procedure with what each crash leaves. In short:
//! the application database's marker decides, and a file that is missing or wrong is refused,
//! never replaced by an empty one.
use anyhow::{bail, ensure, Context, Result};
use serde_json::Value;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions, SqliteSynchronous};
use sqlx::{ConnectOptions, Connection, SqlitePool};
use std::fs::{File, OpenOptions, TryLockError};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use webagent_accounts::account_database::{self as database, Marker};
use webagent_accounts::groups::{self, AccountsId};
use webagent_accounts::{old_rows, RecordCodec, Repository};
use webagent_host_core::AccountsPlace;
use webagent_platform::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use webagent_storage::accounts_cipher::AccountsCipher;
use webagent_storage::codec::Codec;
use webagent_storage::pool::{close_pool, connect_pool};

/// Held while a start looks for the accounts or makes their file.
const MOVE_LOCK: &str = "user_accounts/move.lock";
/// Shared by every program that uses the accounts, taken alone to end every sign-in.
const USE_LOCK: &str = "user_accounts/use.lock";
/// How long a start waits for another program that is starting.
/// Shorter than the time a release gives a program to become healthy.
const MOVE_WAIT: Duration = Duration::from_secs(60);
const USE_WAIT: Duration = Duration::from_secs(5);
/// A loop that stopped a moment ago still looks alive for ten seconds.
const LOOP_WAIT: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 15 });
const POLL: Duration = Duration::from_millis(250);

/// The accounts as this process uses them.
pub struct Accounts {
    pub pool: SqlitePool,
    pub place: AccountsPlace,
}

/// Exclusive right to look for the accounts and to make their file.
pub struct StartLock {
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

impl StartLock {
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
                    "Another program is still starting, which is not a fault. This one waited {} \
                     seconds and ends; start it again",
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
                bail!(
                    "Another program has the accounts for itself; start this one again afterwards"
                )
            }
            Err(TryLockError::Error(error)) => return Err(error.into()),
        }
    }
}

/// Makes sure that no other program uses the accounts. A loop of an older version holds no lock,
/// but reports itself every two seconds.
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

/// Where the accounts of `group` are.
pub(crate) fn database_file(root: &Path, group: &AccountsId) -> PathBuf {
    let id = group.as_str();
    root.join(format!("user_accounts/{id}/{id}.db"))
}
/// `path` with `end` after its whole name (`-wal`, `.new`).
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
/// deleted, so it needs no way to undo. One connection, so its tables are made in order.
async fn connect_unfinished(path: &Path) -> Result<SqlitePool> {
    Ok(SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options(path).journal_mode(SqliteJournalMode::Memory))
        .await?)
}
/// What the file at `path` says about itself. Changes nothing in a file with no log beside it,
/// whatever it is, and leaves no file beside it, also when it is refused. A log that is there is
/// written into the file, as every last connection does.
pub(crate) async fn described(path: &Path, group: &AccountsId) -> Result<database::Description> {
    let mut file = options(path).connect().await?;
    let found = database::description(&mut file, group).await;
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

fn sync_folder(path: &Path) -> Result<()> {
    let folder = path.parent().context("File without a folder")?;
    Ok(webagent_platform::sync_dir(folder)?)
}

/// The first step of a start, before it opens the application database: waits while another
/// program starts, so only one of them makes the file of a new installation.
pub async fn starting(root: &Path) -> Result<StartLock> {
    StartLock::take(root).await
}

/// Finds the accounts for a start that has [`starting`]'s lock, and makes their file for a new
/// installation. Accounts that an older version left in the application database are refused.
pub async fn find(
    root: &Path,
    app: &SqlitePool,
    codec: &Codec,
    lock: StartLock,
) -> Result<Accounts> {
    database::app_schema(app).await?;
    let id = match database::marker(app).await? {
        Marker::OwnFile(id) => id,
        Marker::CopiedBack => bail!("The accounts were copied back into app.db. {OLDER}"),
        Marker::None => {
            ensure!(
                !database::holds_accounts(app).await?,
                "The accounts are still in app.db. {OLDER}"
            );
            make(root, app, codec).await?
        }
    };
    let accounts = own_file(root, app, codec, &id).await;
    if let Ok(accounts) = &accounts {
        delete_old_rows(app, &accounts.pool).await;
    }
    // Held until this process has its share of the use lock.
    drop(lock);
    accounts
}

/// Nothing reads these rows, so a failure is no reason not to start. Each line says what is true
/// at that moment: the rows in app.db can be gone while the record in the file is not.
async fn delete_old_rows(app: &SqlitePool, accounts: &SqlitePool) {
    match old_rows::delete(app, accounts).await {
        Ok(None) => {}
        Ok(Some(gone)) => tracing::info!(
            %gone,
            "The old account rows in the application database are deleted"
        ),
        Err(error) => {
            tracing::warn!(
                error = format!("{error:#}"),
                "The old account rows stay in the application database; the next start tries again"
            );
            return;
        }
    }
    if let Err(error) = old_rows::delete_record(accounts).await {
        tracing::warn!(
            error = format!("{error:#}"),
            "The application database has no old account rows; the first administrator's old \
             record in the accounts' file stays until the next start"
        );
    }
}
const OLDER: &str = "This version does not read them there, and nothing was changed. Start the \
    version that moves them to their own file first: docs/account-databases.md, \"Older accounts\"";

/// Makes the file of a new installation, whose application database holds no accounts, and
/// returns its ID. The commit at the end is the turning point; what a stop before it leaves holds
/// no account and is made again.
async fn make(root: &Path, app: &SqlitePool, codec: &Codec) -> Result<String> {
    let group = AccountsId::app();
    let path = database_file(root, &group);
    let unreadable = || format!("{} cannot be read", path.display());
    if path.try_exists().with_context(unreadable)? {
        let found = described(&path, &group).await.with_context(unreadable)?;
        ensure!(
            !found.in_use && !found.holds_accounts,
            "{} holds accounts, but the application database does not know it: probably an older \
             copy of app.db was put back. Stop the app and put back the app.db that belongs to \
             this file",
            path.display()
        );
        remove(&path)?;
    }
    let file_id = uuid::Uuid::new_v4().simple().to_string();
    make_file(root, app, codec, &group, &file_id).await?;
    database::decide(app, &file_id).await?;
    Ok(file_id)
}

/// Makes the file `file_id` for the accounts of `group`, where none is, and writes it to the
/// disk. Nothing uses it before the application database names it.
pub(crate) async fn make_file(
    root: &Path,
    app: &SqlitePool,
    codec: &Codec,
    group: &AccountsId,
    file_id: &str,
) -> Result<()> {
    let path = database_file(root, group);
    let folder = path.parent().context("File without a folder")?;
    private_folder(folder)?;
    let unfinished = beside(&path, ".new");
    remove(&unfinished)?;
    let (cipher, wrapped_key) = AccountsCipher::create(codec, group.as_str())?;
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&unfinished)?;
    let file = connect_unfinished(&unfinished).await?;
    let made = async {
        database::record_tables(app, &file).await?;
        let keys = Keys {
            app: codec,
            accounts: &cipher,
        };
        Repository::new(&file, app, keys)
            .in_group(group.clone())
            .initialize()
            .await?;
        webagent_storage::revisions::install_accounts(&file).await?;
        webagent_accounts::ensure_tier_tables(&file, 0, false).await?;
        let mut file = file.acquire().await?;
        database::describe(&mut file, group, file_id, &wrapped_key).await?;
        database::description(&mut file, group).await
    }
    .await;
    file.close().await;
    made?;

    // On the disk before app.db can say so: the content, the name and the folders. An old log
    // beside either name would be taken for this file's own.
    no_companions(&unfinished)?;
    no_companions(&path)?;
    // Windows writes a file to the disk only through a handle that may write.
    let content = OpenOptions::new().write(true).open(&unfinished)?;
    content.sync_all()?;
    std::fs::rename(&unfinished, &path)?;
    sync_folder(&path)?;
    sync_folder(folder)?;
    Ok(webagent_platform::sync_dir(root)?)
}
/// Deletes a file that never counted, with what lies beside it.
fn remove(path: &Path) -> Result<()> {
    for end in COMPANIONS {
        match std::fs::remove_file(beside(path, end)) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error.into()),
            _ => {}
        }
    }
    Ok(())
}

/// Opens the accounts' own file, which has to be the one with `id`.
pub(crate) async fn own_file(
    root: &Path,
    app: &SqlitePool,
    codec: &Codec,
    id: &str,
) -> Result<Accounts> {
    let group = AccountsId::app();
    let path = database_file(root, &group);
    let in_use = in_use(root).await?;
    // Read again with this process's share: from here on nobody can change it.
    let marker = database::marker(app).await?;
    ensure!(
        matches!(&marker, Marker::OwnFile(now) if now == id),
        "The accounts' file changed while this program started; start it again"
    );
    let opened = async {
        let (pool, cipher) = open_file(&path, codec, &group, id).await?;
        anyhow::Ok(Accounts {
            pool,
            place: AccountsPlace {
                cipher: Some(cipher),
                in_use,
                groups: Arc::default(),
            },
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

/// Opens the existing file at `path`, which has to be the file `file_id` of `group`.
async fn open_file(
    path: &Path,
    codec: &Codec,
    group: &AccountsId,
    file_id: &str,
) -> Result<(SqlitePool, AccountsCipher)> {
    ensure!(path.try_exists()?, "The file is missing");
    // Before the pool, which would write into an empty file.
    let found = described(path, group).await?;
    ensure!(
        found.file_id == file_id,
        "It is another file than the one in use"
    );
    let cipher = AccountsCipher::open(codec, group.as_str(), &found.wrapped_key)?;
    // The app's own accounts have as many connections as app.db, a client's group a few.
    let pool = connect_pool(path, group.is_app(), false).await?;
    if !found.in_use {
        database::mark_in_use(&pool).await?;
    }
    Ok((pool, cipher))
}

/// Tells the file at `path` from every copy of it: a restart or a release keeps the file, a backup
/// put back is a new one. Without the device, whose number can change at a start of the machine.
/// Where no time of creation can be read the mark says so, and is another one when it can.
fn file_mark(path: &Path) -> Result<String> {
    let file = std::fs::metadata(path)?;
    let made = file.created().ok();
    let made = made.and_then(|made| made.duration_since(std::time::UNIX_EPOCH).ok());
    let made = made.map_or_else(|| "-".to_owned(), |made| made.as_nanos().to_string());
    Ok(format!("{}:{made}", file.ino()))
}

/// Opens the file `file_id` of a client group and brings its tables up to this version, as every
/// start does for the app's own.
pub(crate) fn open_group<'a>(
    root: &'a Path,
    app: &'a SqlitePool,
    codec: &'a Codec,
    group: &'a AccountsId,
    file_id: &'a str,
) -> Pin<Box<dyn Future<Output = Result<(SqlitePool, AccountsCipher)>> + Send + 'a>> {
    // Boxed: requests open a group too, and this is rare and long beside one allocation.
    Box::pin(async move {
        let path = database_file(root, group);
        let opened = async {
            let (pool, cipher) = open_file(&path, codec, group, file_id).await?;
            let keys = Keys {
                app: codec,
                accounts: &cipher,
            };
            let accounts = Repository::new(&pool, app, keys).in_group(group.clone());
            accounts.initialize_file().await?;
            if accounts.notice_restored_file(&file_mark(&path)?).await? {
                tracing::warn!(
                    group = group.as_str(),
                    "A backup of these accounts was put back: the sign-in from the website is off"
                );
            }
            accounts.repair_client_index().await?;
            webagent_storage::revisions::install_accounts(&pool).await?;
            webagent_accounts::ensure_tier_tables(&pool, 0, false).await?;
            anyhow::Ok((pool, cipher))
        };
        opened
            .await
            .with_context(|| format!("The accounts in {} cannot be used", path.display()))
    })
}

/// Makes a group for the client `owner` without an agent. Tests only: the app makes one with
/// `group_making::make`.
#[cfg(any(test, feature = "test-support"))]
pub async fn make_group(
    root: &Path,
    app: &SqlitePool,
    codec: &Codec,
    owner: &str,
) -> Result<AccountsId> {
    let group = AccountsId::parse(&format!("acc_{}", uuid::Uuid::new_v4().simple()))?;
    let file_id = uuid::Uuid::new_v4().simple().to_string();
    sqlx::query(
        "INSERT INTO account_groups(accounts_id,owner_id,file_id,state,created_at)
        VALUES(?,?,?,'making',unixepoch())",
    )
    .bind(group.as_str())
    .bind(owner)
    .bind(&file_id)
    .execute(app)
    .await?;
    make_file(root, app, codec, &group, &file_id).await?;
    sqlx::query("UPDATE account_groups SET state='in_use' WHERE accounts_id=?")
        .bind(group.as_str())
        .execute(app)
        .await?;
    Ok(group)
}

/// Both keys, without a storage handle.
pub(crate) struct Keys<'a> {
    pub app: &'a Codec,
    pub accounts: &'a AccountsCipher,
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
/// finishes what a stop left. Returns how many records it ended. A client's group whose file does
/// not open stops nothing else: the rest is ended first, and then the error names it.
pub async fn end_all_sign_ins(root: &Path) -> Result<u64> {
    let app = connect_pool(&as_its_owner(root)?, true, false).await?;
    let ended = async {
        let _lock = StartLock::take(root).await?;
        database::app_schema(&app).await?;
        let _alone = alone(root, &app).await?;
        let mut ended = 0;
        if let Marker::OwnFile(id) = database::marker(&app).await? {
            ended += end_in_file(root, &AccountsId::app(), &id).await?;
        }
        let mut left = Vec::new();
        for (group, id) in groups::finished(&app).await? {
            match end_in_file(root, &group, &id).await {
                Ok(records) => ended += records,
                // A deletion that was stopped after its file had gone: nobody signs in there.
                // When that cannot be told, it counts as not ended, and the rest still is.
                Err(_) if deleted_file(root, &app, &group).await.unwrap_or(false) => {}
                Err(error) => left.push(format!("{error:#}")),
            }
        }
        // The application database has sign-ins of its own, and may have old rows.
        ended += database::end_sign_ins(&mut *app.acquire().await?, true).await?;
        ensure!(
            left.is_empty(),
            "Everything else was ended ({ended} records), but not this. {}",
            left.join("; ")
        );
        anyhow::Ok(ended)
    }
    .await;
    close_pool(&app).await;
    ended
}

/// Whether `group` is being deleted and its file is gone already.
async fn deleted_file(root: &Path, app: &SqlitePool, group: &AccountsId) -> Result<bool> {
    let deleting: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM account_groups WHERE accounts_id=? AND state='deleting')",
    )
    .bind(group.as_str())
    .fetch_one(app)
    .await?;
    Ok(deleting && !database_file(root, group).try_exists()?)
}

/// Ends every sign-in in the file `file_id` of `group`.
async fn end_in_file(root: &Path, group: &AccountsId, file_id: &str) -> Result<u64> {
    let path = database_file(root, group);
    let own = async {
        let mut file = options(&path).connect().await?;
        let found = database::description(&mut file, group).await?;
        ensure!(
            found.file_id == file_id,
            "It is another file than the one in use"
        );
        let ended = database::end_sign_ins(&mut file, false).await?;
        file.close().await?;
        anyhow::Ok(ended)
    };
    own.await
        .with_context(|| format!("The sign-ins in {} were not ended", path.display()))
}
