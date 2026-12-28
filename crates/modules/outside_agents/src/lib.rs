//! Connections of outside agents: the plain rules, without storage or network
//! (docs/outside-agents.md).
mod address;
mod client;
mod connection;
mod fixed;
mod link;
mod proof;
mod request;
mod work;

pub use address::Address;
pub use client::{
    client_of_document, document_address, logo_of_document, Client, Registration, RegistrationFault,
};
pub use connection::{
    raised, Approved, Basis, ClientFacts, Connection, EndReason, Pause, Standing, Way,
};
pub use fixed::{token_client, Life, NO_END};
pub use link::{
    hex, is_link_token, is_page_credential, link_token, LinkFacts, LinkRefusal, Who,
    LINKS_PER_REQUEST, LINK_SECONDS, PAGE_PREFIX, PAGE_SECONDS, REOPEN_AFTER,
};
pub use proof::{client_key, pkce_matches, same_resource};
pub use request::{answer_address, Asked, Fault, Unreadable};
pub use work::{child, child_of, connection_of_chat, origin};
