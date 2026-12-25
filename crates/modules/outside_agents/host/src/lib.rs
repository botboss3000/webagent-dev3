//! Connections of outside agents (docs/outside-agents.md): the only writer of
//! `outside_connections` and `outside_tokens`, and the check of the person's present rights
//! that every use of a connection repeats. Times are Unix seconds, given by the caller.
mod standing;
mod store;
mod tokens;

pub use standing::{carried_on, check, still_open};
pub use store::{end, pass, schema};
pub use tokens::{exchange, issue_code, refresh, revoke, Exchange, Refresh, Refusal, Tokens};

#[cfg(test)]
mod tests;
