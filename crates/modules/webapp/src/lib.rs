//! Native Webapp delivery, presentation configuration and user navigation preferences.
//! Authentication and package availability are composed by the host; no App/Store dependency.
pub mod chat_images;
pub mod configuration;
pub mod feedback;
pub mod pages;
pub mod preferences;
pub mod preview_address;
pub mod web_config;
#[cfg(test)]
mod web_config_tests;
