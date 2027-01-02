//! Access and account handlers on the app state (root split T3.2' AA1): the administrator's access
//! routes, plans and billing, the owner dashboard, credential authorization, sign-in, account
//! management, registration and the request limits. Routers are built here and merged by the root.
pub mod account_authentication;
pub mod account_management;
// The Plan panel's billing routes: Unix server builds only (absent from Core, Windows, Android).
#[cfg(all(unix, feature = "server-bins"))]
pub mod billing;
pub mod client_people;
pub mod guest_archive;
pub mod guest_rules;
pub mod message_counts;
pub mod owner_dashboard;
pub mod phase3_api;
pub mod plans;
pub mod registration;
pub mod request_limits;
pub mod sign_in_group;
pub mod unreadable_accounts;
pub mod website_return;

// Shared imports of the moved modules (each has `use crate::*` or `use super::*`).
#[allow(unused_imports)]
use anyhow::{anyhow, Result};
#[allow(unused_imports)]
use axum::{
    extract::{DefaultBodyLimit, Path, Query, Request},
    http::{HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post, put},
    Json, Router,
};
#[allow(unused_imports)]
use serde::Deserialize;
#[allow(unused_imports)]
use serde_json::{json, Value};
#[allow(unused_imports)]
use sha2::{Digest, Sha256};
#[allow(unused_imports)]
use std::{collections::HashMap, sync::Arc};
#[allow(unused_imports)]
use webagent_access as access;
#[allow(unused_imports)]
use webagent_access_host_storage::{AccessPolicyStore, AccessRepositoryStore, CapabilityStore};
#[allow(unused_imports)]
use webagent_accounts_host::AccountsStore;
#[allow(unused_imports)]
use webagent_app_state::App;
// Handlers take the app state's request extractor (pinned catalog, adoption records), never axum's.
pub(crate) use webagent_app_state::State;
#[allow(unused_imports)]
use webagent_host_core::{bad, conflict, now, uuid, Api, ApiError};
#[allow(unused_imports)]
use webagent_notifications_host_storage::UserNotices;
#[allow(unused_imports)]
use webagent_store_host::store::StoreExt as StoreRootExt;
#[allow(unused_imports)]
use webagent_store_host::Store;

/// The root's `crate::store` paths as the moved code names them.
#[allow(unused_imports)]
pub mod store {
    pub use webagent_store_host::store::StoreExt as StoreRootExt;
    pub use webagent_store_host::*;
}
