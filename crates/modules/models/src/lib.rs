//! Model catalogs, selection, provider IO and runtime; foreign authority is supplied by its owner.
pub mod provider;
pub mod providers;

pub fn valid_model(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= 128
        && model
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'/' | b':'))
}

pub mod account_catalog;
pub mod backup_policy;
pub mod catalog_switch;
pub mod compaction;
pub mod custom;
pub mod decision;
pub mod discovery;
pub mod facts;
pub mod health;
pub mod health_settings;
pub mod levels;
pub mod model_draft;
#[path = "selection.rs"]
pub mod model_selection;
pub mod platform_catalog;
pub mod provider_test;
pub mod storage;
pub mod transport;

pub mod api;
pub mod runtime;
pub mod settings;

#[cfg(test)]
mod catalog_switch_tests;
#[cfg(test)]
mod model_io_tests;

mod agent_rosters;
