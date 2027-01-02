//! The website pass: a client's server vouches for the person signed in on its website with a
//! short-lived signed pass (a JWT, HS256 only), so they need no second account here.
//!
//! This crate holds only the rules: making keys ([`Key`]), checking a pass ([`check`]) and the
//! limits ([`Limits`]). The caller finds the key by [`key_id`] among the live keys of the agent's
//! own connection, passes the time in, and decides everything that needs stored records: whether
//! the connection is on, the website, the person's account and whether they are blocked.
//!
//! A pass says who somebody is, never what they may do: a role, a level or any other claim is
//! ignored. Its email is the client's word only and must not count as a verified address.
mod key;
mod limits;
mod pass;
mod refusal;

pub use key::{Key, KeyError};
pub use limits::{Limits, LimitsError, ValidLimits};
pub use pass::{check, key_id, Person, MAX_PASS_BYTES};
pub use refusal::{Refusal, REFUSED};
