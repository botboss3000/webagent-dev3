//! Browser notifications (Web Push) for a person's own devices: the device records
//! ([`store`]) and the live settings ([`settings`]). Keys, encryption, the routes and the
//! sender live in the separate `webagent-push` crate (`crates/modules/notifications/push`),
//! which the accounts and host-core crates do not compile; see `docs/push-notifications.md`.
pub mod settings;
pub mod store;

pub use settings::{Audience, Settings};
pub use store::{end_sign_in, schema, End};
