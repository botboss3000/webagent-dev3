//! The people in clients' accounts, as far as an administrator of the app looks after them: find
//! somebody, suspend and restore them (docs/account-databases.md, "Suspending somebody in a
//! client's accounts"). Blocking somebody from one agent is its owner's (Members & Access).
use crate::sign_in_group::named_agent;
use crate::store::StoreRootExt;
use crate::{json, Api, ApiError, App, Deserialize, Json, Path, Query, State, StatusCode, Value};
use axum::Extension;
use webagent_accounts::suspension::Refused;
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_app_runs::{administrator, stop_user_runs};

/// People one answer names; a longer start of the name finds the others.
const SHOWN: u32 = 50;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Search {
    /// An agent's ID or short name: whose accounts are searched.
    agent: Option<String>,
    /// The start of a username in them; empty or absent: everybody.
    search: Option<String>,
    /// Or the ID the client's own website gives somebody, compared exactly.
    website_id: Option<String>,
    /// Or exactly one person, in whichever client's accounts they are.
    user_id: Option<String>,
}

fn not_found(message: &str) -> ApiError {
    ApiError(StatusCode::NOT_FOUND, message.into())
}
const NOBODY: &str = "Nobody in a client's accounts has this ID";

/// `GET /admin/access/client-accounts`: people to suspend or restore; without a search, only
/// whether any client has accounts.
pub async fn find(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Query(query): Query<Search>,
) -> Api {
    administrator(&app, &identity).await?;
    let given = [&query.search, &query.website_id];
    if given
        .into_iter()
        .flatten()
        .any(|text| text.chars().count() > 128)
    {
        return Err(crate::bad("The name or ID is too long"));
    }
    if query.search.is_some() && query.website_id.is_some() {
        return Err(crate::bad(
            "Search by name or by the website's ID, not both",
        ));
    }
    let people = match (query.agent, query.user_id) {
        (None, None) => {
            let groups = webagent_accounts::groups::finished(&app.store.app_pool).await?;
            return Ok(Json(json!({"groups":groups.len()})));
        }
        (Some(agent), None) => {
            let (_, group) = named_agent(&app, &agent)
                .await?
                .ok_or_else(|| not_found("There is no agent with this name or ID"))?;
            if group.is_app() {
                return Err(not_found(
                    "This agent uses the app's own accounts; they are in the lists of this page",
                ));
            }
            let accounts = GroupAccounts::open(&app.store, group).await?;
            let repository = accounts.repository();
            match &query.website_id {
                Some(subject) => {
                    let found = repository.person_of_website(subject).await?;
                    found.into_iter().collect()
                }
                None => {
                    let start = query.search.as_deref().unwrap_or_default();
                    repository.people_named(start, SHOWN + 1).await?
                }
            }
        }
        (None, Some(user)) => {
            let accounts = clients_accounts(&app, &user).await?;
            let repository = accounts.repository();
            let found = repository.person_for_administrator(&user).await?;
            vec![found.ok_or_else(|| not_found(NOBODY))?]
        }
        (Some(_), Some(_)) => {
            return Err(crate::bad("Name an agent or a person, not both"));
        }
    };
    let more = people.len() > SHOWN as usize;
    let people: Vec<Value> = people.into_iter().take(SHOWN as usize).collect();
    Ok(Json(json!({"people":people,"more":more})))
}

/// The client's accounts `user` is in.
async fn clients_accounts<'a>(app: &'a App, user: &str) -> Result<GroupAccounts<'a>, ApiError> {
    let accounts = GroupAccounts::of_user(&app.store, user).await?;
    if accounts.is_app() {
        return Err(not_found(NOBODY));
    }
    Ok(accounts)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Suspension {
    expected_revision: u64,
    suspended: bool,
}

/// `PUT /admin/access/client-accounts/{id}`.
pub async fn change(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Path(id): Path<String>,
    Json(body): Json<Suspension>,
) -> Api {
    // Runs to its end when the browser or a proxy gives up waiting, so no work goes on.
    webagent_boundary::spawn(change_now(app, identity, id, body))
        .await
        .map_err(|error| ApiError::from(crate::anyhow!(error)))?
}

async fn change_now(app: App, identity: Value, id: String, body: Suspension) -> Api {
    administrator(&app, &identity).await?;
    // Before the gate, which everybody waits for: opening a file takes time.
    let accounts = clients_accounts(&app, &id).await?;
    let by = identity["_user_id"].as_str().unwrap_or_default();
    let changed = {
        let _guard = app.gate.lock().await;
        // The administrator may have been removed while this waited.
        administrator(&app, &identity).await?;
        let repository = accounts.repository();
        repository
            .set_suspended(&id, body.expected_revision, body.suspended, by)
            .await
            .map_err(|error| match error.downcast::<Refused>() {
                Ok(refused) => crate::conflict(refused.0),
                Err(error) => error.into(),
            })?
    };
    // The full entry is in the client's own file, written with the change. This one is for the
    // app's own history and cannot be written together with it.
    let entry = json!({"user_id":id,"accounts_id":accounts.id().as_str(),
        "status":changed["status"],"by":by});
    let history = app.store.access_repository();
    if let Err(error) = history.note_client_person(&entry).await {
        tracing::error!(account = %id, %error, "A client's person was changed without an entry in the app's history");
    }
    let mut answer = json!({"person":{"user_id":id,"status":changed["status"],
        "access_revision":changed["access_revision"]}});
    // The change is saved and decides every access from now on; this ends waiting work at once.
    // A failure is reported, never as a failed change.
    if body.suspended {
        let cause = "the account was suspended";
        if let Err(error) = stop_user_runs(&app, &id, None, cause).await {
            answer["follow_up_error"] = json!(error.1);
        }
    }
    Ok(Json(answer))
}
