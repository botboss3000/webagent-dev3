//! Connections of outside agents: the plain rules, without storage or network
//! (docs/outside-agents.md).
mod address;
mod client;
mod connection;
mod link;
mod proof;
mod request;
mod work;

pub use address::{resource_address, resource_of_path};
pub use client::{client_of_document, document_address, Client, Registration, RegistrationFault};
pub use connection::{
    raised, Approved, Basis, ClientFacts, Connection, EndReason, Pause, Standing, Way,
};
pub use link::{
    hex, is_link_token, is_page_credential, link_token, LinkFacts, LinkRefusal, Who,
    LINKS_PER_REQUEST, LINK_SECONDS, PAGE_PREFIX, PAGE_SECONDS, REOPEN_AFTER,
};
pub use proof::{client_key, pkce_matches, same_resource};
pub use request::{answer_address, Asked, Fault, Unreadable};
pub use work::{child, child_of, connection_of_chat, origin};
