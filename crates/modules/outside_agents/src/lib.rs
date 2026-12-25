//! Connections of outside agents: the plain rules, without storage or network
//! (docs/outside-agents.md).
mod address;
mod client;
mod connection;
mod proof;

pub use address::{resource_address, resource_of_path};
pub use client::{client_of_document, document_address, Client, Registration, RegistrationFault};
pub use connection::{
    raised, Approved, Basis, ClientFacts, Connection, EndReason, Pause, Standing, Way,
};
pub use proof::{client_key, pkce_matches, same_resource};
