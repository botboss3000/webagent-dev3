//! Access storage records on the storage handle, compiled outside the root package. Import the trait to call its methods on the root `Store`.
pub mod accounts;
pub mod capabilities;
pub mod policy;
pub mod repository;

pub use accounts::AccountsInit;
pub use capabilities::CapabilityStore;
pub use policy::AccessPolicyStore;
pub use repository::AccessRepositoryStore;
