//! Files storage records on the storage handle, compiled outside the root package. Import the trait to call its methods on the root `Store`.
pub mod attachments;
pub mod compression_upkeep;
pub mod storage_limits;

pub use attachments::{AttachmentStoreExt, StorageInputs};
pub use compression_upkeep::CompressionUpkeep;
pub use storage_limits::StorageLimitsStoreExt;
