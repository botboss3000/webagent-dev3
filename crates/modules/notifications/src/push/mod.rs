//! Browser notifications (Web Push) for a person's own devices: which runs notify
//! ([`events`]), staging them with the run ([`stage`]), the device records ([`store`]), the
//! waiting jobs ([`jobs`]), who is looking ([`presence`]), what a notification says and when it
//! waits ([`decide`]) and the live settings ([`settings`]). Keys, encryption, the routes and the
//! sender live in the separate `webagent-push` crate (`crates/modules/notifications/push`),
//! which the accounts and host-core crates do not compile; see `docs/push-notifications.md`.
pub mod decide;
pub mod events;
pub mod help;
pub mod jobs;
pub mod message;
pub mod model;
pub mod presence;
pub mod settings;
pub mod stage;
pub mod store;

pub use settings::{Audience, Settings};
pub use store::{end_sign_in, schema, End};
