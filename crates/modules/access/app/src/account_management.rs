//! Route extraction and live Access/Storage composition for the native Accounts controllers.
use crate::*;
use axum::{extract::Path, Extension, Json};
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_access_host_storage::AccountsInit;
pub use webagent_accounts::api::{NewAccount, ProfileChange};
use webagent_accounts_host::group_accounts::GroupAccounts;
/// The accounts module's host view of the app. `App` lives in `webagent-app-state`, so the root
/// implements `webagent_accounts::api::Host` on this transparent wrapper (orphan rule).
///
/// EXIT: the wrapper goes once the `Host` impl's two root calls (`phase3_api::administrator` and
/// `guest_retention::guest_created`) live below the root; `impl Host for App` then moves to the
/// crate that owns those calls, and the 37 call sites pass `&app` again.
#[repr(transparent)]
pub struct AccountsHost(pub App);

// A second field or another representation would make the cast in `host` unsound: fail the build.
const _: () = assert!(std::mem::size_of::<AccountsHost>() == std::mem::size_of::<App>());
const _: () = assert!(std::mem::align_of::<AccountsHost>() == std::mem::align_of::<App>());

/// View a borrowed app as the accounts host, without copying it.
fn host(app: &App) -> &AccountsHost {
    // SAFETY: `AccountsHost` is `#[repr(transparent)]` over exactly one field of type `App`
    // (guarded by the size and alignment assertions above), so it has the same layout and
    // validity as `App`, and the returned shared reference borrows `app` for the same lifetime.
    // Only shared references are cast; there is no `&mut` cast.
    unsafe { &*(app as *const App as *const AccountsHost) }
}

impl AccountsHost {
    /// The host view of a borrowed app (see `host`).
    pub fn of(app: &App) -> &AccountsHost {
        host(app)
    }
}

impl std::ops::Deref for AccountsHost {
    type Target = App;
    fn deref(&self) -> &App {
        &self.0
    }
}

impl webagent_accounts::api::Host for AccountsHost {
    fn initial_guest_access(&self) -> webagent_accounts::InitialAccess<'_> {
        access::initial_guest_access()
    }
    fn administrator_account(&self, record: &Value) -> webagent_accounts::api::Result<bool> {
        Ok(access::Principal::from_account(record)?.administrator())
    }
    fn registration_policy(&self) -> webagent_accounts::api::Result<Value> {
        Ok(self.store.read_access_policy()?)
    }
    fn set_registration_policy(
        &self,
        registration: &str,
        expected: Option<u64>,
    ) -> webagent_accounts::api::Result<()> {
        Ok(self
            .store
            .set_registration_policy_revision(registration, expected)?)
    }
    async fn create_administrator<'a>(
        &'a self,
        username: &'a str,
        hash: &'a str,
        generation: &'a str,
    ) -> webagent_accounts::api::Result<()> {
        Ok(self
            .store
            .create_admin_account(username, hash, generation)
            .await?)
    }
    async fn agent_uses<'a>(
        &'a self,
        agent: Option<&'a str>,
        group: &'a webagent_accounts::groups::AccountsId,
    ) -> webagent_accounts::api::Result<bool> {
        // No agent, or none that is known: the app's own accounts, as when the group was chosen.
        let used = match agent {
            Some(agent) => self.store.accounts_id_of_agent(agent).await?,
            None => None,
        };
        Ok(used.map_or(group.is_app(), |used| used == *group))
    }
    async fn guest_created<'a>(
        &'a self,
        id: &'a str,
        now: u64,
    ) -> webagent_accounts::api::Result<()> {
        Ok(webagent_app_state::guest_created(&self.0.store.app_pool, id, now).await?)
    }
    async fn activate_registered_user<'a>(
        &'a self,
        id: &'a str,
    ) -> webagent_accounts::api::Result<()> {
        let assignment = access::initial_user_access();
        self.store
            .update_account_access(id, 1, access::AccountStatus::Active, assignment.tier_id)
            .await?;
        Ok(())
    }

    fn initial_user_access(&self) -> webagent_accounts::InitialAccess<'_> {
        access::initial_user_access()
    }
    fn administrator<'a>(
        &'a self,
        identity: &'a Value,
    ) -> impl std::future::Future<Output = webagent_accounts::api::Result<()>> + Send + 'a {
        async move {
            phase3_api::administrator(&self.0, identity).await.map_err(
                |ApiError(status, message)| webagent_accounts::api::Error::Public(status, message),
            )
        }
    }
    fn account_view(&self, record: &Value) -> webagent_accounts::api::Result<Value> {
        let principal = access::Principal::from_account(record)?;
        Ok(
            json!({"user_id":principal.user_id,"username":record["username"],"status":principal.status,"role":principal.role,"tier_id":principal.tier_id,"tier_until":record["tier_until"],"access_revision":principal.access_revision}),
        )
    }
    fn user_counts<'a>(
        &'a self,
        user: &'a str,
    ) -> impl std::future::Future<Output = webagent_accounts::api::Result<Option<(i64, i64)>>> + Send + 'a
    {
        async move {
            let counts = async {
                let view = self.store.for_user(user).await?;
                let sessions = sqlx::query_scalar(
                    "SELECT COUNT(*) FROM docs WHERE key>='session:' AND key<'session;'",
                )
                .fetch_one(&view.pool)
                .await?;
                let messages = sqlx::query_scalar("SELECT COUNT(*) FROM chat")
                    .fetch_one(&view.pool)
                    .await?;
                anyhow::Ok((sessions, messages))
            };
            match counts.await {
                Ok(counts) => Ok(Some(counts)),
                Err(error) => {
                    let error = webagent_storage_host::fault::unless_busy(error)?;
                    tracing::warn!(account = user, %error, "Listed an account without its chats");
                    Ok(None)
                }
            }
        }
    }
    fn gate(&self) -> &webagent_gate::Gate {
        &self.gate
    }
    async fn account_notice<'a>(
        &'a self,
        user: &'a str,
        message: &'a str,
    ) -> webagent_accounts::api::Result<()> {
        use webagent_notifications_host_storage::UserNotices as _;
        let written: anyhow::Result<()> = async {
            self.store
                .for_user(user)
                .await?
                .add_notice("account_security", "warning", message)
                .await?;
            Ok(())
        }
        .await;
        if let Err(error) = &written {
            // The change it reports is already committed; the failure must still be seen.
            tracing::warn!(%error, "account security entry was not written");
        }
        Ok(written?)
    }
}
pub async fn accounts(State(app): State<App>, Extension(identity): Extension<Value>) -> Api {
    let mut page = webagent_accounts::api::accounts(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &identity,
    )
    .await?;
    page.0["billing"] = app.store.access_repository().billing_marks().await?;
    Ok(page)
}
pub async fn guest_creations(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    axum::extract::Query(query): axum::extract::Query<webagent_accounts::api::GuestCreationsQuery>,
) -> Api {
    webagent_accounts::api::guest_creations(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &identity,
        query,
        now(),
    )
    .await
    .map_err(Into::into)
}
pub async fn create_account(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<NewAccount>,
) -> Api {
    webagent_accounts::api::create_account(
        &app.store.accounts_repository(),
        AccountsHost::of(&app),
        &identity,
        body,
    )
    .await
    .map_err(Into::into)
}
pub async fn change_profile(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<ProfileChange>,
) -> Api {
    let accounts = GroupAccounts::of_user(&app.store, &id).await?;
    webagent_accounts::api::change_profile(
        &accounts.repository(),
        AccountsHost::of(&app),
        &identity,
        &id,
        body,
    )
    .await
    .map_err(Into::into)
}
pub async fn account_sessions(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let accounts = GroupAccounts::of_user(&app.store, &id).await?;
    webagent_accounts::api::account_sessions(
        &accounts.repository(),
        AccountsHost::of(&app),
        &identity,
        &id,
        crate::now(),
    )
    .await
    .map_err(Into::into)
}
pub async fn revoke_account_session(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path((id, session_id)): Path<(String, String)>,
) -> Api {
    let accounts = GroupAccounts::of_user(&app.store, &id).await?;
    webagent_accounts::api::revoke_account_session(
        &accounts.repository(),
        AccountsHost::of(&app),
        &identity,
        &id,
        &session_id,
        crate::now(),
    )
    .await
    .map_err(Into::into)
}
/// The full verified address of an account, recorded as an event.
pub async fn account_email(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let accounts = GroupAccounts::of_user(&app.store, &id).await?;
    webagent_accounts::email::admin_show(
        &accounts.repository(),
        AccountsHost::of(&app),
        &identity,
        &id,
    )
    .await
    .map_err(Into::into)
}
/// Send the account's own reset mail to its verified address (administrators only).
pub async fn account_password_reset(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let accounts = GroupAccounts::of_user(&app.store, &id).await?;
    webagent_accounts::password_reset::admin_send(
        &accounts.repository(),
        AccountsHost::of(&app),
        &identity,
        &id,
        crate::now(),
    )
    .await
    .map_err(Into::into)
}
/// An account's second factors: on or off and recovery codes left (administrators only).
pub async fn account_second_factors(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let accounts = GroupAccounts::of_user(&app.store, &id).await?;
    webagent_accounts::second_factor::admin_summary(
        &accounts.repository(),
        AccountsHost::of(&app),
        &identity,
        &id,
    )
    .await
    .map_err(Into::into)
}
/// Remove an account's second factors (administrators only; every sign-in of it ends).
pub async fn remove_account_second_factors(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
) -> Api {
    let accounts = GroupAccounts::of_user(&app.store, &id).await?;
    webagent_accounts::second_factor::admin_remove(
        &accounts.repository(),
        AccountsHost::of(&app),
        &identity,
        &id,
    )
    .await
    .map_err(Into::into)
}
