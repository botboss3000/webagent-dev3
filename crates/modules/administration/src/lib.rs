//! Administration: protected operator tools and APIs over the build broker.
//!
//! This crate holds the rules its host crate (`webagent-administration-host`) and the
//! root share: which native tools are Administrator tools, the schema each one reads
//! from its tool folder, how model arguments are projected before they reach the
//! broker, and the checks on broker notices, dashboard requests.
//! Model arguments never choose identity, agent, workspace, credentials, host origin
//! or a Docker command; the host attaches those.
pub mod app_defaults;
pub mod arguments;
pub mod audit_copy;
pub mod board;
pub mod broker_failures;
pub mod broker_sleep;
pub mod dashboard;
pub mod find_ranking;
pub mod live_preview;
pub mod notices;
pub mod opt_in_tests;
pub mod queue_hold;
pub mod renewal;
pub mod schemas;
pub mod steward;
pub mod supply_chain;
pub mod tools;
