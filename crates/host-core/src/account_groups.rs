//! The clients' groups of accounts that are open in this process, at most
//! [`max_open_groups`] of them. The app's own accounts are not among them: they are always open.
use anyhow::Result;
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::future::Future;
use std::ops::Deref;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::OwnedSemaphorePermit;
use webagent_storage::accounts_cipher::AccountsCipher;
use webagent_storage::pool::{close_pool, connect_wait_ms, max_open_groups, Busy, SlotQueue};

/// A client group's open file with its key.
pub struct OpenGroup {
    pub pool: SqlitePool,
    pub cipher: AccountsCipher,
    file_id: String,
    /// Its place among the open groups, free again when this is dropped.
    _slot: OwnedSemaphorePermit,
}

/// Keeps the group open. Fields are dropped in order: the group no longer counts as used when a
/// waiting request is woken to close it.
pub struct GroupUse {
    group: Arc<OpenGroup>,
    _idle: Idle,
}
impl Deref for GroupUse {
    type Target = OpenGroup;
    fn deref(&self) -> &OpenGroup {
        &self.group
    }
}
struct Idle(Arc<SlotQueue>);
impl Drop for Idle {
    fn drop(&mut self) {
        self.0.plane_went_idle();
    }
}

pub struct OpenGroups {
    slots: Arc<SlotQueue>,
    open: Mutex<HashMap<String, Arc<OpenGroup>>>,
    /// Held while one request opens a group, so that many at once open it only once.
    opening: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
}
impl Default for OpenGroups {
    fn default() -> Self {
        Self::new(max_open_groups())
    }
}
impl OpenGroups {
    pub fn new(limit: usize) -> Self {
        Self {
            slots: SlotQueue::new(limit),
            open: Mutex::default(),
            opening: Mutex::default(),
        }
    }
    fn open(&self) -> MutexGuard<'_, HashMap<String, Arc<OpenGroup>>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn used(&self, group: &Arc<OpenGroup>) -> GroupUse {
        GroupUse {
            group: Arc::clone(group),
            _idle: Idle(Arc::clone(&self.slots)),
        }
    }
    fn get(&self, id: &str, file_id: &str) -> Option<GroupUse> {
        self.open()
            .get(id)
            .filter(|group| group.file_id == file_id)
            .map(|group| self.used(group))
    }
    /// Closes one group that nobody uses; false when all are in use.
    async fn close_unused(&self) -> bool {
        let unused = {
            let mut open = self.open();
            let id = open
                .iter()
                .find(|(_, group)| Arc::strong_count(group) == 1)
                .map(|(id, _)| id.clone());
            id.and_then(|id| open.remove(&id))
        };
        let Some(group) = unused else {
            return false;
        };
        // Its place becomes free only after its connections are gone.
        close_pool(&group.pool).await;
        true
    }

    /// The group `id` in the file `file_id`, opened with `connect` when it is not open yet.
    ///
    /// # Errors
    /// What `connect` refuses, or `webagent_storage::pool::Busy` when every open group stays in
    /// use for the time a request may wait.
    pub async fn get_or_open<F, Fut>(&self, id: &str, file_id: &str, connect: F) -> Result<GroupUse>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<(SqlitePool, AccountsCipher)>>,
    {
        if let Some(group) = self.get(id, file_id) {
            return Ok(group);
        }
        let until = tokio::time::Instant::now() + Duration::from_millis(connect_wait_ms());
        // One entry for each client group at most, so they may stay.
        let opening = Arc::clone(
            self.opening
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(id.to_owned())
                .or_default(),
        );
        let _opening = tokio::time::timeout_at(until, opening.lock())
            .await
            .map_err(|_| Busy)?;
        if let Some(group) = self.get(id, file_id) {
            return Ok(group);
        }
        let slot = self.slots.take(until, || self.close_unused()).await?;
        let (pool, cipher) = connect().await?;
        let mine = Arc::new(OpenGroup {
            pool,
            cipher,
            file_id: file_id.to_owned(),
            _slot: slot,
        });
        self.open().insert(id.to_owned(), Arc::clone(&mine));
        Ok(self.used(&mine))
    }
}
