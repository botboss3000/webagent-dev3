//! The stored connections of outside agents (docs/outside-agents.md), the tables of the links and
//! pages that end with them, and what one may do now.
//! Times are Unix seconds, given by the caller.
mod handover;
pub mod standing;
pub mod store;
mod work;

pub use standing::{carried_on, still_open, Carried};
pub use work::{allowed, move_label};
