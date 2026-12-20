//! Notifications storage records on the storage handle, compiled outside the root package. Import the trait to call its methods on the root `Store`.
pub mod user_notices;

pub use user_notices::UserNotices;
