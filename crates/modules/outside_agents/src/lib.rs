//! Connections of outside agents: the plain rules, without storage or network
//! (docs/outside-agents.md).
mod connection;
mod proof;

pub use connection::{
    raised, Approved, Basis, ClientFacts, Connection, EndReason, Pause, Standing, Way,
};
pub use proof::{client_key, pkce_matches, same_resource};
