//! The last look at two accounts, kept as the first look of the next access check.
//!
//! An access check reads the accounts, then the agent's records, then the accounts again; when
//! both looks are equal, all of it was true together. The last look of one check is as good a
//! first look for the next one: it, too, was taken before the agent's records are read. Nothing
//! is trusted for being recent. The accounts are read after the agent's records in every check,
//! and only bytes equal to that reading decide: nobody is let in or refused before it.
//!
//! Equal bytes mean unchanged because every save of an account encrypts its record with a new
//! random nonce, and `account_rows`, the only writer, stores nothing but freshly sealed records.
//! Only sealed records of accounts that exist are kept: never an opened one, a missing account,
//! an error or a decision.
use sqlx::SqlitePool;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Mutex, MutexGuard, OnceLock, PoisonError},
};
use webagent_accounts::StoredAccounts;

/// Pairs kept at once. When full all are dropped, which costs each pair one more read.
const KEPT_PAIRS: usize = 512;
/// A nonce (12 bytes) and an authentication tag (16): anything shorter was never sealed. A longer
/// record need not be sealed; opening it, after the last look, refuses it then.
const SEALED_LEAST: usize = 28;

/// The files a look reads: the caller's accounts and the owner's. They are the same unless the
/// caller belongs to a client group (`client_accounts.rs`).
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct Files {
    caller: PathBuf,
    owner: PathBuf,
}
impl Files {
    pub(crate) fn new(caller: &SqlitePool, owner: &SqlitePool) -> Self {
        let file = |pool: &SqlitePool| pool.connect_options().get_filename().to_path_buf();
        Self {
            caller: file(caller),
            owner: file(owner),
        }
    }
}
impl From<&SqlitePool> for Files {
    fn from(accounts: &SqlitePool) -> Self {
        Self::new(accounts, accounts)
    }
}

/// The files, the caller, and the owner if one was asked for.
type Pair = (Files, String, Option<String>);

fn kept() -> MutexGuard<'static, HashMap<Pair, StoredAccounts>> {
    static KEPT: OnceLock<Mutex<HashMap<Pair, StoredAccounts>>> = OnceLock::new();
    KEPT.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

fn pair(files: impl Into<Files>, caller: &str, owner: Option<&str>) -> Pair {
    (files.into(), caller.to_owned(), owner.map(str::to_owned))
}

/// The rounds of one access check ([`crate::storage::Repository::look_at_accounts`]).
#[derive(Default)]
pub struct Looks {
    begun: bool,
    /// What this check read last, and of whom: the first look of its next round.
    own: Option<(Pair, StoredAccounts)>,
    /// The first look of this round was kept from an earlier check.
    from_earlier: bool,
    disturbed: u8,
}

impl Looks {
    /// The look to start this round from, if there is one: in the first round a kept one of an
    /// earlier check, later only this check's own last reading of the same accounts.
    pub(crate) fn start(
        &mut self,
        files: impl Into<Files>,
        caller: &str,
        owner: Option<&str>,
    ) -> Option<StoredAccounts> {
        let pair = pair(files, caller, owner);
        if self.begun {
            self.from_earlier = false;
            return self
                .own
                .take()
                .filter(|(of, _)| *of == pair)
                .map(|(_, look)| look);
        }
        self.begun = true;
        let look = kept().get(&pair).cloned();
        self.from_earlier = look.is_some();
        look
    }

    /// Takes the last look of this round, for the next round and for the next check.
    pub(crate) fn end(
        &mut self,
        files: impl Into<Files>,
        caller: &str,
        owner: Option<&str>,
        look: &StoredAccounts,
    ) {
        let files = files.into();
        self.own = keep(files.clone(), caller, owner, look)
            .then(|| (pair(files, caller, owner), look.clone()));
    }

    /// Counts a round whose looks differ; false after the third. A difference to a look of an
    /// earlier check is not counted, as the change may be long past. That can only be the first
    /// round, so a check always ends.
    pub(crate) fn may_repeat(&mut self) -> bool {
        if !self.from_earlier {
            self.disturbed += 1;
        }
        self.disturbed < 3
    }
}

/// Keeps a look just taken; or forgets the pair and answers false when an account is missing or
/// not sealed.
pub(crate) fn keep(
    files: impl Into<Files>,
    caller: &str,
    owner: Option<&str>,
    look: &StoredAccounts,
) -> bool {
    let sealed = |record: &Option<Vec<u8>>| {
        record
            .as_ref()
            .is_some_and(|bytes| bytes.len() >= SEALED_LEAST)
    };
    let pair = pair(files, caller, owner);
    let mut kept = kept();
    if !sealed(&look.caller) || (owner.is_some() && !sealed(&look.owner)) {
        kept.remove(&pair);
        return false;
    }
    if kept.len() >= KEPT_PAIRS && !kept.contains_key(&pair) {
        kept.clear();
    }
    kept.insert(pair, look.clone());
    true
}

/// Forgets every look at this database.
#[cfg(test)]
pub(crate) fn forget(accounts: &SqlitePool) {
    let options = accounts.connect_options();
    kept().retain(|(files, _, _), _| files.owner.as_path() != options.get_filename());
}

/// Whether a look at this pair is kept.
#[cfg(test)]
pub(crate) fn is_kept(accounts: &SqlitePool, caller: &str, owner: Option<&str>) -> bool {
    kept().contains_key(&pair(accounts, caller, owner))
}
