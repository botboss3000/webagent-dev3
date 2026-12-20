//! Files storage records on the storage handle, compiled outside the root package. Import the trait to call its methods on the root `Store`.
pub mod compression_upkeep;

pub use compression_upkeep::CompressionUpkeep;
