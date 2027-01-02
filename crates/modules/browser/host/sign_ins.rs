//! The sign-ins a person saves from the browser inside the app, for the server browser
//! (docs/browser-sign-ins.md). Everything is decided here at each request: who asks, whether this
//! agent may go on in the server browser for them, and whether the website is allowed now.
use super::{site_id, site_key};
use crate::store::StoreRootExt;
use crate::*;
use axum::{http::HeaderMap, Extension};
use webagent_access::personal_reach::PersonalReach;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_browser as rules;
use webagent_browser::sign_ins::SavedBy;
use webagent_browser_relay::{app_person, page_opens};
use webagent_notifications_host_storage::add_notice_in;
use webagent_storage::docs;

const VAULT: &str = "core_vault:";
/// The most vault entries one person has (`webagent_abilities_host_storage`, `save_credential`).
const MAX_ENTRIES: usize = 100;
/// The chats a page may name: those with a tab and the one that is open.
const MAX_CHATS: usize = 21;

/// Whose sign-in it is and which agents may use it later.
struct Keeper {
    store: Store,
    reach: PersonalReach,
    owner: String,
    /// The linked browser that asks, its id and name; `None` for the browser inside the app.
    linked: Option<(String, String)>,
}

/// What a Save leaves for the page: nothing of what it sent.
enum Kept {
    Saved(String),
    /// The saved one signs in by itself, and this one could not.
    Better,
    NotOurs,
    /// What is kept is not what the card spoke of.
    Newer,
    Full,
    TooLarge,
}

fn refused(why: &str) -> ApiError {
    ApiError(StatusCode::CONFLICT, why.into())
}

/// `{action, user, origin, chats}` with `ask` → `{offer, saved, signs_in, owner_only}`: whether the
/// card may be shown, `saved` naming what is kept now; `save` with `replaces` (that name), `cookies`
/// and `login` → `{saved, version}`; `renew` with `version` and
/// `cookies` → `{renewed}`, false once that sign-in was removed or saved anew elsewhere.
pub(crate) async fn page_sign_in(
    Extension(app): Extension<App>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let (user, agent) = app_person(&app, &headers).await?;
    let bad = || ApiError(StatusCode::BAD_REQUEST, "Not a sign-in to save".into());
    // Another window of the web browser may have signed somebody else in to the app meanwhile: what
    // one person typed is never kept for another.
    if input["user"] != user {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Somebody else is signed in to the app now. Reload this page.".into(),
        ));
    }
    let origin = rules::sign_ins::origin(&input["origin"]).ok_or_else(bad)?;
    let chats: Vec<&str> = input["chats"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|chat| chat.len() <= 64)
        .take(MAX_CHATS)
        .collect();
    let keeper = match keeper(&app, &user, &agent, access::browser_choice::may_move).await? {
        Some(keeper) if page_opens(&app, &user, &agent, &chats, origin).await? => keeper,
        _ if input["action"] == "ask" => return Ok(Json(json!({"offer":false}))),
        _ => {
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                "Sign-ins for this website can't be saved with this agent now".into(),
            ))
        }
    };
    let cookies = || rules::sign_ins::cookies(&input["cookies"], origin).ok_or_else(bad);
    Ok(Json(match input["action"].as_str() {
        Some("ask") => offer(&keeper, origin).await?,
        Some("save") => {
            let login = match &input["login"] {
                Value::Null => None,
                login => Some(rules::sign_ins::login(login, origin).ok_or_else(bad)?),
            };
            let replaces = input["replaces"].as_str();
            answer(save(&keeper, origin, replaces, cookies()?, login).await?)?
        }
        Some("renew") => {
            let version = input["version"].as_str().ok_or_else(bad)?;
            json!({"renewed":renew(&keeper, origin, version, cookies()?).await?})
        }
        _ => return Err(bad()),
    }))
}

/// What the card may say about `origin`: what is kept there now.
async fn offer(keeper: &Keeper, origin: &str) -> Result<Value> {
    let saved = keeper
        .store
        .get(&site_key(origin, &keeper.reach))
        .await?
        .filter(|saved| keeper.reach.admits(saved["owner"].as_str()));
    Ok(
        json!({"offer":true,"saved":saved.as_ref().map(rules::sign_ins::edition),
        "signs_in":saved.as_ref().is_some_and(rules::sign_ins::signs_in),
        "owner_only":!keeper.reach.all()}),
    )
}

/// What a Save answers.
fn answer(kept: Kept) -> Result<Value, ApiError> {
    Err(refused(match kept {
        Kept::Saved(version) => return Ok(json!({"saved":true,"version":version})),
        Kept::Better => {
            "A sign-in with a password is already saved for this website, so it was kept."
        }
        Kept::NotOurs => "The sign-in saved for this website can't be changed with this agent.",
        Kept::Newer => {
            "A sign-in for this website was saved or removed meanwhile, so nothing was changed."
        }
        Kept::Full => "Your saved passwords are full (100). Remove one, then sign in again.",
        Kept::TooLarge => "This website's sign-in is too large to save.",
    }))
}

/// The same for the person's own browser, asked by its extension with the device's secret:
/// `{action, call, origin}` with `ask` → as above; `save` with `replaces` and `login` →
/// `{saved, version}`. Only a login is kept, never cookies, and nothing saved is ever given out
/// but the name of its version. `call`: an action this browser was given lately, which names the chat.
pub(crate) async fn extension_sign_in(
    State(app): State<App>,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let device = super::admit(&app, &headers).await?;
    let bad = || ApiError(StatusCode::BAD_REQUEST, "Not a sign-in to save".into());
    let origin = rules::sign_ins::origin(&input["origin"]).ok_or_else(bad)?;
    let call = json!({"id":input["call"]});
    let id = super::call_id(&call)?;
    let asks = match input["action"].as_str() {
        Some("ask") => true,
        Some("save") => false,
        _ => return Err(bad()),
    };
    let Some(keeper) = extension_keeper(&app, &device, id, origin).await? else {
        if asks {
            return Ok(Json(json!({"offer":false})));
        }
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "Sign-ins for this website can't be saved with this agent now".into(),
        ));
    };
    if asks {
        return Ok(Json(offer(&keeper, origin).await?));
    }
    let login = rules::sign_ins::login(&input["login"], origin).ok_or_else(bad)?;
    let replaces = input["replaces"].as_str();
    let kept = save(&keeper, origin, replaces, Vec::new(), Some(login)).await?;
    Ok(Json(answer(kept)?))
}

/// Where a login typed in `device`'s browser is kept: for the agent of a chat that had an action
/// done there lately, on a website that agent may use in this chat and the person agreed to.
async fn extension_keeper(
    app: &App,
    device: &super::Device,
    id: &str,
    origin: &str,
) -> Result<Option<Keeper>> {
    let store = &app.store;
    let key = format!("{}{}:{id}", super::CALLS, device.user);
    let given = |call: &Value| {
        call["device"] == device.id.as_str()
            && matches!(
                call["state"].as_str(),
                Some("claimed" | "replied" | "failed")
            )
            && !rules::stale(call, now())
    };
    let Some(call) = store.get(&key).await?.filter(given) else {
        return Ok(None);
    };
    let sid = call["session"].as_str().unwrap_or_default();
    // Looked up for this person: the chat is in its owner's own database, and they may have left it.
    let Ok(place) = crate::shared_chat::resolve(app, sid, &device.user).await else {
        return Ok(None);
    };
    let agent = place.agent_id;
    let moves = access::browser_choice::own_may_move;
    let Some(mut keeper) = keeper(app, &device.user, &agent, moves).await? else {
        return Ok(None);
    };
    let linked = format!("{}{}:{}", super::DEVICES, device.user, device.id);
    let linked = store.get(&linked).await?.unwrap_or_default();
    keeper.linked = Some((device.id.clone(), text(&linked["name"])));
    if !page_opens(app, &device.user, &agent, &[sid], origin).await? {
        return Ok(None);
    }
    if super::needs_consent(store, &device.user, &agent).await? {
        let sites = call["sites"].as_array().into_iter().flatten();
        let sites: Vec<String> = sites
            .filter_map(|it| it.as_str().map(str::to_owned))
            .collect();
        // A website allowed only since, or only in the browser inside the app, was not agreed to.
        if rules::site_entry(origin, &sites).is_none() {
            return Ok(None);
        }
        let agreed = super::agreed_sites(&keeper.store, &agent, &sites).await?;
        let visit = json!({"action":"open","url":origin});
        if rules::consent_refusal(&visit, &sites, &agreed).is_err() {
            return Ok(None);
        }
    }
    Ok(Some(keeper))
}

/// Where `user` keeps sign-ins for `agent`, when the agent goes on in the server browser for them
/// once the app is closed: its setting, this person's permission there, and never a visitor.
async fn keeper(
    app: &App,
    user: &str,
    agent: &str,
    moves: fn(&Value) -> bool,
) -> Result<Option<Keeper>> {
    let of_agent = app.store.for_agent(agent).await?;
    let mut abilities = of_agent.agent_abilities_for(agent).await?;
    if !moves(&abilities) {
        return Ok(None);
    }
    let access = app.store.live_access(user, agent).await?;
    if !access.admitted() || access.principal.role == webagent_access::Role::Guest {
        return Ok(None);
    }
    access.capability_level.decorate_visibility(&mut abilities);
    abilities["settings"][rules::SERVER_ABILITY]["browser"] = json!("server");
    let none = Value::Null;
    let decided = crate::live_tool_decision(app, &access, "browser_read", &abilities, &none, &none);
    if decided.permission == access::Permission::Off {
        return Ok(None);
    }
    Ok(Some(Keeper {
        store: app.store.for_user(user).await?,
        reach: access.personal_reach(),
        owner: access.agent_owner_id.clone(),
        linked: None,
    }))
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

/// Keeps the sign-in and its vault entries in one step: all of it or nothing.
async fn save(
    keeper: &Keeper,
    origin: &str,
    replaces: Option<&str>,
    cookies: Vec<Value>,
    login: Option<rules::sign_ins::Login>,
) -> Result<Kept> {
    let store = &keeper.store;
    let (key, id) = (
        site_key(origin, &keeper.reach),
        site_id(origin, &keeper.reach),
    );
    let mut tx = store.pool_for(&key).begin_with("BEGIN IMMEDIATE").await?;
    let before = match docs::read(&mut tx, &key).await? {
        Some(raw) => Some(store.decode_document(&mut tx, &raw).await?),
        None => None,
    };
    if before.as_ref().map(rules::sign_ins::edition).as_deref() != replaces {
        return Ok(Kept::Newer);
    }
    if let Some(before) = &before {
        if !keeper.reach.admits(before["owner"].as_str()) {
            return Ok(Kept::NotOurs);
        }
        if login.is_none() && rules::sign_ins::signs_in(before) {
            return Ok(Kept::Better);
        }
    }
    let replaced = before.is_some();
    let mut changed = Vec::new();
    let mut login_by = Value::Null;
    let (steps, login_url) = match &login {
        // The way to sign in again stays: this session has no better one.
        None => match before.filter(rules::sign_ins::has_steps) {
            Some(before) => {
                login_by = rules::sign_ins::login_by(&before);
                (before["steps"].clone(), text(&before["login_url"]))
            }
            None => (json!([]), format!("{origin}/")),
        },
        Some(login) => {
            let (left, gone) = remove_entries(store, &mut tx, &id).await?;
            changed.extend(gone);
            if left + 2 > MAX_ENTRIES {
                return Ok(Kept::Full);
            }
            let names = rules::sign_ins::entry_names(origin);
            for (name, value) in names.iter().zip([&login.user.value, &login.password.value]) {
                let entry = json!({"name":name,"revision":1,"origin":origin,"value":value,
                    "owner":keeper.owner,"purpose":rules::sign_ins::PURPOSE,"site":id});
                let key = format!("{VAULT}{name}");
                store.write_document(&mut tx, &key, &entry).await?;
                changed.push(key);
            }
            (rules::sign_ins::steps(login, &names), login.url.clone())
        }
    };
    let version = Uuid::new_v4().to_string();
    let saved_by = match &keeper.linked {
        Some((device, name)) => SavedBy::Linked { device, name },
        None => SavedBy::App,
    };
    let record = json!({"origin":origin,"cookies":cookies,"vault":rules::step_vaults(&steps),
        "steps":steps,"login_url":login_url,"saved_at":now(),"last_used":now(),
        "status":"signed_in","owner":keeper.owner,"id":id,"version":version,
        "saved_by":saved_by.record(),"login_by":login_by});
    if serde_json::to_vec(&record)?.len() > rules::SITE_MAX_BYTES {
        return Ok(Kept::TooLarge);
    }
    write(store, &mut tx, &key, &record, replaced).await?;
    tx.commit().await?;
    changed.push(key);
    for key in &changed {
        store.invalidate_document(key);
    }
    Ok(Kept::Saved(version))
}

/// Writes a sign-in that was just saved, with the notification its person gets about it: both or
/// neither, as somebody else may have saved it in their name.
async fn write(
    store: &Store,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    key: &str,
    record: &Value,
    replaced: bool,
) -> Result<()> {
    store.write_document(tx, key, record).await?;
    let told = rules::sign_ins::saved_notice(record, replaced);
    let reference = rules::sign_ins::notice_reference(record);
    let severity = if rules::sign_ins::from_linked(record) {
        "warning"
    } else {
        "info"
    };
    let kind = "account_security";
    let unread = rules::sign_ins::SAVED_BEFORE;
    add_notice_in(store, tx, &reference, kind, severity, &told, unread).await
}

/// Keeps `record`, which an agent's approved `save_login` made in the server browser.
pub(super) async fn keep(store: &Store, key: &str, mut record: Value) -> Result<()> {
    record["saved_by"] = SavedBy::Server.record();
    let mut tx = store.pool_for(key).begin_with("BEGIN IMMEDIATE").await?;
    let replaced = docs::read(&mut tx, key).await?.is_some();
    write(store, &mut tx, key, &record, replaced).await?;
    tx.commit().await?;
    store.invalidate_document(key);
    Ok(())
}

/// Newer cookies for the sign-in `version`, as long as it is the one that is kept.
async fn renew(keeper: &Keeper, origin: &str, version: &str, cookies: Vec<Value>) -> Result<bool> {
    let reach = &keeper.reach;
    let change = |saved: Option<Value>| match saved {
        Some(mut saved) if saved["version"] == version && reach.admits(saved["owner"].as_str()) => {
            let before = saved.clone();
            saved["cookies"] = json!(cookies);
            saved["status"] = json!("signed_in");
            let fits = serde_json::to_vec(&saved).is_ok_and(|it| it.len() <= rules::SITE_MAX_BYTES);
            (Some(if fits { saved } else { before }), fits)
        }
        other => (other, false),
    };
    keeper.store.update(&site_key(origin, reach), change).await
}

/// Deletes the vault entries made for the sign-in `id`: how many entries are left, and the keys
/// that went. The caller commits and forgets what it kept of them.
async fn remove_entries(
    store: &Store,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    id: &str,
) -> Result<(usize, Vec<String>)> {
    let (mut left, mut gone) = (0, Vec::new());
    for raw in docs::scan(tx, VAULT).await? {
        let entry = store.decode_document(tx, &raw).await?;
        match entry["name"].as_str() {
            Some(name) if rules::sign_ins::made_for(&entry, id) => {
                let key = format!("{VAULT}{name}");
                docs::remove(tx, &key).await?;
                gone.push(key);
            }
            _ => left += 1,
        }
    }
    Ok((left, gone))
}

/// Deletes the saved sign-in `id` with the vault entries made for it; false when there is none.
/// Entries the person saved in another way stay.
pub(super) async fn forget(store: &Store, id: &str) -> Result<bool> {
    let key = format!("{}{id}", rules::SITE_PREFIX);
    let mut tx = store.pool_for(&key).begin_with("BEGIN IMMEDIATE").await?;
    if docs::read(&mut tx, &key).await?.is_none() {
        return Ok(false);
    }
    docs::remove(&mut tx, &key).await?;
    let (_, mut changed) = remove_entries(store, &mut tx, id).await?;
    tx.commit().await?;
    changed.push(key);
    for key in &changed {
        store.invalidate_document(key);
    }
    Ok(true)
}
