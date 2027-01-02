//! The accounts a request is about: the app's own or those of one client group, behind one
//! repository type, so a handler is written once.
//!
//! Which group comes from one of four places: the agent somebody signs in for, the cookie or
//! one-time value they bring, or the ID of a person already known. A group that is named but
//! cannot be used is an error, never the app's own accounts instead.
use crate::groups::{self, ClientGroup};
use crate::{AccountsCodec, AccountsStore};
use anyhow::Result;
use serde_json::Value;
use webagent_access::client_accounts::OpenAccounts as _;
use webagent_accounts::groups::{cookie_group, named_group, AccountsId};
use webagent_accounts::{RecordCodec, Repository};
use webagent_host_core::StoreCore;

/// One group of accounts, open as long as this lives.
pub enum GroupAccounts<'a> {
    App(&'a StoreCore),
    Client(ClientGroup<'a>),
}

/// The key of whichever group it is.
pub enum AnyCodec<'a> {
    App(AccountsCodec<'a>),
    Client(&'a ClientGroup<'a>),
}
impl AnyCodec<'_> {
    fn codec(&self) -> &dyn RecordCodec {
        match self {
            Self::App(codec) => codec,
            Self::Client(group) => *group,
        }
    }
}
impl RecordCodec for AnyCodec<'_> {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.codec().seal(value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        self.codec().unseal(value)
    }
    fn seal_app(&self, value: &Value) -> Result<Vec<u8>> {
        self.codec().seal_app(value)
    }
    fn unseal_app(&self, value: &[u8]) -> Result<Value> {
        self.codec().unseal_app(value)
    }
}

impl<'a> GroupAccounts<'a> {
    /// # Errors
    /// The group is unknown, unfinished, being deleted or cannot be opened.
    pub async fn open(store: &'a StoreCore, group: AccountsId) -> Result<Self> {
        Ok(if group.is_app() {
            Self::App(store)
        } else {
            Self::Client(groups::open(store, group).await?)
        })
    }
    /// Where the cookie `token` is looked up. Anybody can send one, so a value that is no cookie,
    /// or names a group the app does not have, is looked up among the app's own accounts, which
    /// have no such sign-in.
    ///
    /// # Errors
    /// The app has the group, but it cannot be opened.
    pub async fn of_cookie(store: &'a StoreCore, token: &str) -> Result<Self> {
        Self::named(store, cookie_group(token)).await
    }
    /// The same for a one-time value: a mailed link or a second sign-in step.
    pub async fn of_value(store: &'a StoreCore, value: &str) -> Result<Self> {
        Self::named(store, named_group(value).map(|(group, _)| group)).await
    }
    async fn named(store: &'a StoreCore, group: Option<AccountsId>) -> Result<Self> {
        match group {
            Some(group)
                if !group.is_app()
                    && webagent_accounts::groups::usable(&store.app_pool, &group).await? =>
            {
                Self::open(store, group).await
            }
            _ => Ok(Self::App(store)),
        }
    }
    /// The group of `user`. Somebody nobody knows is looked up among the app's own accounts,
    /// where every function says so itself.
    pub async fn of_user(store: &'a StoreCore, user: &str) -> Result<Self> {
        if store.accounts_repository().account_exists(user).await? {
            return Ok(Self::App(store));
        }
        Ok(groups::of_client(store, user)
            .await?
            .map_or(Self::App(store), Self::Client))
    }
    /// The group of a signed-in request: the one the middleware found its sign-in in.
    pub async fn of_request(store: &'a StoreCore, doc: &Value) -> Result<Self> {
        match doc[REQUEST_GROUP].as_str() {
            Some(group) => Self::open(store, AccountsId::parse(group)?).await,
            None => Self::of_user(store, doc["_user_id"].as_str().unwrap_or("admin")).await,
        }
    }

    pub fn is_app(&self) -> bool {
        matches!(self, Self::App(_))
    }
    pub fn id(&self) -> AccountsId {
        match self {
            Self::App(_) => AccountsId::app(),
            Self::Client(group) => group.id(),
        }
    }
    pub fn repository(&self) -> Repository<'_, AnyCodec<'_>> {
        let (accounts, app, codec) = match self {
            Self::App(store) => (
                &store.accounts_pool,
                &store.app_pool,
                AnyCodec::App(AccountsCodec(store)),
            ),
            Self::Client(group) => (group.pool(), group.app_pool(), AnyCodec::Client(group)),
        };
        Repository::new(accounts, app, codec).in_group(self.id())
    }
}

/// Where the middleware leaves the group of a request's sign-in, beside `_user_id`.
pub const REQUEST_GROUP: &str = "_accounts_id";
