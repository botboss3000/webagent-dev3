//! The root's adapter type for foreign port traits.
//!
//! `Store` is `webagent-storage-host`'s [`StorageStore`]. A port trait from another crate (the
//! engine, models, manager, agents and diagnostics ports) may not be implemented for it here
//! (orphan rule) while its methods still need root code, so those impls live on `PortStore`,
//! a transparent wrapper. Each impl leaves for `StorageStore` (and this type goes) once its root
//! dependencies are in crates; see "PORTSTORE EXIT" in the root-split notes.
use webagent_storage_host::StorageStore;

/// The storage handle as the root's port adapter: exactly one field, the store itself.
#[repr(transparent)]
#[derive(Clone)]
pub struct PortStore(pub StorageStore);

// A second field or another representation would make the cast in `port` unsound: fail the
// build instead.
const _: () = assert!(std::mem::size_of::<PortStore>() == std::mem::size_of::<StorageStore>());
const _: () = assert!(std::mem::align_of::<PortStore>() == std::mem::align_of::<StorageStore>());

/// View a borrowed store as the port adapter, without copying it.
fn port(store: &StorageStore) -> &PortStore {
    // SAFETY: `PortStore` is `#[repr(transparent)]` over exactly one field, of type
    // `StorageStore` (guarded by the size and alignment assertions above), so it has the same
    // layout and validity as `StorageStore`, and the returned shared reference borrows `store`
    // for the same lifetime. Only shared references are cast; there is no `&mut` cast.
    unsafe { &*(store as *const StorageStore as *const PortStore) }
}

impl PortStore {
    /// The port adapter for a borrowed store (see `port`).
    pub fn of(store: &StorageStore) -> &PortStore {
        port(store)
    }
}

impl std::ops::Deref for PortStore {
    type Target = StorageStore;
    fn deref(&self) -> &StorageStore {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::StoreRootExt;

    #[tokio::test]
    async fn the_port_view_is_the_same_store() {
        let root = tempfile::tempdir().unwrap();
        let store = crate::Store::open(root.path()).await.unwrap();
        let view = PortStore::of(&store);
        assert!(std::ptr::eq(&view.0, &store));
        // One real call through a port trait reaches the same database.
        StoreRootExt::put(&store, "session:s", &serde_json::json!({"id": "s"}))
            .await
            .unwrap();
        let read = webagent_engine::runtime::ports::ScopedStorage::get(view, "session:s")
            .await
            .unwrap();
        assert_eq!(read.unwrap()["id"], "s");
    }
}
