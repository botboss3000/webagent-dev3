//! Connections of outside agents (docs/outside-agents.md): the only writer of
//! `outside_connections`, `outside_tokens`, `handover_links` and `handover_pages`, and the check of the person's present rights
//! that every use of a connection repeats. Times are Unix seconds, given by the caller.
mod clients;
mod consent;
mod handover;
mod handover_page;
mod https;
mod links;
mod routes;
mod service;
mod standing;
mod store;
mod tokens;

pub use clients::{client, Unknown};
pub use handover::{from_page, page_bearer, page_record};
pub use links::{link_for, Handed, Renew, PAGE_KEY};
pub use routes::{public_router, signed_in_router};
pub use service::service;
pub use standing::{carried_on, check, still_open};
pub use store::{end, pass, schema};
pub use tokens::{exchange, issue_code, refresh, revoke, Exchange, Refresh, Refusal, Tokens};

#[cfg(test)]
mod consent_tests;
#[cfg(test)]
mod links_tests;
#[cfg(test)]
mod routes_tests;
#[cfg(test)]
mod tests;
