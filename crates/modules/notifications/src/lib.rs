//! Notifications: metadata-only lifecycle events, distinct from private chat events.
//!
//! Every module stages notifications inside its own write transaction on the user plane
//! ([`outbox::stage`]); one relay copies committed staging rows into the application outbox
//! ([`outbox::relay`]), where retention prunes them ([`outbox::prune`]) and installation
//! administrators read them by cursor ([`outbox::page`]). Readers authenticate with revocable
//! event-reader credentials ([`readers`]) and hold bounded connections ([`connections`]).
//! Administrator alerts for security events are separate rows with their own live
//! configuration ([`alerts`]). Account mail (verification links and the administrator's test
//! mail) has its own durable outbox and SMTP sender ([`mail`]).
//! Which staff members should see an open request for help is indexed here ([`help_alerts`]),
//! and which chats of others they joined ([`staff_chats`]).
//! Browser notifications on a person's own devices keep their device records here ([`push`]).
//! What agents did is kept for the Notifications page ([`agent_news`]), and what a person wants to
//! hear about, there and on the phone, in [`choices`].
//!
//! This crate takes borrowed pools and transactions; the root `Store`, `App` and HTTP
//! handlers are the host adapters under `host/`. Optional outbound delivery is the separate
//! `webagent-outbound-notifications` package.

pub mod agent_news;
pub mod alerts;
mod app_messages;
pub mod callback_storage;
pub mod callbacks;
pub mod choices;
pub mod connections;
pub mod cursor;
pub mod help_alerts;
pub mod mail;
pub mod outbox;
pub mod push;
pub mod readers;
pub mod staff_chats;
pub mod staging;

pub use outbox::{page, prune, relay, schema, stage, stage_run, Plane, Source, RETENTION_SECONDS};

use std::time::{SystemTime, UNIX_EPOCH};

/// Current Unix time in whole seconds.
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock is after the Unix epoch")
        .as_secs()
}
