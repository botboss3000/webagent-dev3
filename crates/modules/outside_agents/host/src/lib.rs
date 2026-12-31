//! Connections of outside agents (docs/outside-agents.md): how one is made, renewed and given
//! up, and the links and pages through which its person answers. The stored records and the check of the person's present rights that every use repeats
//! are in `host-storage`. Times are Unix seconds, given by the caller.
mod card;
mod clients;
mod connections;
mod consent;
mod find;
mod fixed;
mod following;
mod handover;
mod handover_page;
mod hold;
mod icon;
use webagent_web_egress as https;
mod links;
mod routes;
mod service;
mod tokens;
mod visitor;

pub use card::{card, open_addresses};
pub use clients::{client, Unknown};
pub use connections::{close_on_screen, end_own, own_connections, stop_ended};
pub use following::{following, Following};
pub use handover::{from_page, page_bearer, page_record};
pub use handover_page::beside_panels;
pub use hold::{held, held_in, stopped};
pub use https::{post, Answer, Failure};
pub use links::{link_for, Handed, Renew, PAGE_KEY};
pub use routes::{public_router, signed_in_router};
pub use service::service;
pub use standing::check;
pub use store::{end, pass, schema};
pub use tokens::{exchange, issue_code, refresh, revoke, Exchange, Refresh, Refusal, Tokens};
pub use visitor::{forget_guest, kept_until, visitors_allowed};
pub use webagent_outside_agents_host_storage::{carried_on, still_open, Carried};

use webagent_outside_agents_host_storage::{standing, store};

#[cfg(test)]
mod card_tests;
#[cfg(test)]
mod connections_tests;
#[cfg(test)]
mod consent_tests;
#[cfg(test)]
mod fixed_tests;
#[cfg(test)]
mod links_tests;
#[cfg(test)]
mod routes_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod visitor_tests;
