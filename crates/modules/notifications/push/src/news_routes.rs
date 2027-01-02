//! The routes of the Notifications page about agents (docs/agent-notifications.md): what agents did,
//! and what the person wants to hear about. Only a person's own sign-in, and only their own rows.
use crate::staff_requests::own_sign_in;
use axum::extract::Query;
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde_json::{json, Value};
use std::collections::HashMap;
use webagent_access::identity::Identity;
use webagent_accounts_host::AccountsStore;
use webagent_app_state::App;
use webagent_chat_host_storage::help_alerts::agent_name;
use webagent_host_core::{bad, conflict, now, Api, ApiError};
use webagent_notifications::agent_news::{self, Entry, Filter, Named, Which};
use webagent_notifications::choices::{self, Choices};
use webagent_notifications::help_alerts;
use webagent_notifications::push::help;
use webagent_notifications_host_storage::UserNotices;
use webagent_store_host::Store;

/// Entries one answer holds.
const ROWS: i64 = 50;
/// Minutes a notification can be put away for: up to seven days.
const LATER: std::ops::RangeInclusive<i64> = 1..=7 * 24 * 60;
/// Most of either kind one look for pop-ups gives.
const FRESH: i64 = 20;

/// The address's `before`, `agent`, `type` and `unread=1`.
fn filter(asked: &HashMap<String, String>) -> Result<Filter<'_>, ApiError> {
    let before = asked
        .get("before")
        .map(|id| id.parse().map_err(|_| bad("Invalid notification")))
        .transpose()?;
    Ok(Filter {
        before,
        agent: asked.get("agent").map(String::as_str),
        kind: asked.get("type").map(String::as_str),
        unread: asked.get("unread").is_some_and(|value| value == "1"),
    })
}

fn at() -> i64 {
    i64::try_from(now()).unwrap_or(i64::MAX)
}

pub(crate) async fn list(
    Extension(app): Extension<App>,
    Query(asked): Query<HashMap<String, String>>,
) -> Api {
    list_in(&app.store, app.identity.as_deref(), &asked).await
}

/// `next` is the id to ask `before` for older entries, null at the end. An entry about a chat the
/// person can no longer see is removed instead of shown.
async fn list_in(
    store: &Store,
    identity: Option<&Identity>,
    asked: &HashMap<String, String>,
) -> Api {
    let user = own_sign_in(identity)?;
    let filter = filter(asked)?;
    let pool = &store.0.core.app_pool;
    agent_news::mark_looked(pool, user, at()).await?;
    let entries = agent_news::list(pool, user, filter, ROWS).await?;
    let full = i64::try_from(entries.len()).is_ok_and(|count| count == ROWS);
    let next = entries.last().filter(|_| full).map(|entry| entry.id);
    let rows = readable(store, user, entries).await?;
    let unread = agent_news::unread(pool, user).await?;
    Ok(Json(
        json!({"entries": rows, "next": next, "unread": unread}),
    ))
}

/// `entries` as the page shows them. One about a chat `user` can no longer see is removed.
async fn readable(store: &Store, user: &str, entries: Vec<Entry>) -> Result<Vec<Value>, ApiError> {
    let pool = &store.0.core.app_pool;
    let mut reach: HashMap<String, bool> = HashMap::new();
    let mut names: HashMap<String, Option<String>> = HashMap::new();
    let mut rows = Vec::with_capacity(entries.len());
    for entry in entries {
        if !reach.contains_key(&entry.session_id) {
            let access =
                webagent_app_chat_access::resolve_store(store, &entry.session_id, user).await;
            let seen = match &access {
                Ok(_) => true,
                Err(error) if webagent_app_chat_access::is_refusal(error) => {
                    agent_news::lost_chat(pool, user, &entry.session_id).await?;
                    false
                }
                // Not readable just now: left out of this answer only.
                Err(_) => false,
            };
            reach.insert(entry.session_id.clone(), seen);
        }
        if !reach[&entry.session_id] {
            continue;
        }
        if !names.contains_key(&entry.agent_id) {
            let name = agent_name(&store.0, &entry.agent_id).await.ok();
            names.insert(entry.agent_id.clone(), name);
        }
        let Ok(body) = store.0.core.unseal(&entry.body) else {
            continue;
        };
        rows.push(json!({
            "id": entry.id, "type": entry.kind, "session_id": entry.session_id,
            "agent": {"id": entry.agent_id, "name": names[&entry.agent_id]},
            "title": body["title"], "text": body["text"], "severity": body["severity"],
            "created_at": entry.event_at, "read_at": entry.read_at,
        }));
    }
    Ok(rows)
}

pub(crate) async fn fresh(
    Extension(app): Extension<App>,
    Query(asked): Query<HashMap<String, String>>,
) -> Api {
    fresh_in(&app.store, app.identity.as_deref(), &asked).await
}

/// What came since the last look of an open app, for its pop-ups: the address gives the `agents`,
/// `notices`, `help` and `back` marks of the last answer. Without them it only gives the marks, so
/// an app that was just opened shows nothing old. `agents` counts milliseconds, `notices` ids and
/// `help` seconds; `back` is the time of the look, from which what was put away counts as new
/// again. `asked` holds the people who ask for a person, as `GET /staff-requests` lists them.
async fn fresh_in(
    store: &Store,
    identity: Option<&Identity>,
    asked: &HashMap<String, String>,
) -> Api {
    let user = own_sign_in(identity)?;
    let mark = |name: &str| {
        asked
            .get(name)
            .map(|mark| mark.parse::<i64>().map_err(|_| bad("Invalid mark")))
            .transpose()
    };
    let (agents_since, notices_since, help_since) =
        (mark("agents")?, mark("notices")?, mark("help")?);
    let back_at = at();
    // An app opened before this mark existed has none: nothing came back to it.
    let back_since = mark("back")?.unwrap_or(back_at);
    let pool = &store.0.core.app_pool;
    let unread = store.0.unread_notices().await?;
    let notices_at = unread.first().map_or(0, |(id, _)| *id);
    let Json(waiting) = crate::staff_requests::list_in(&store.0, identity).await?;
    let mut asked_for = waiting["requests"].as_array().cloned().unwrap_or_default();
    let asked_at = |request: &Value| request["requested_at"].as_i64().unwrap_or_default();
    let help_at = asked_for.iter().map(asked_at).max().unwrap_or_default();
    let (Some(agents_since), Some(notices_since), Some(help_since)) =
        (agents_since, notices_since, help_since)
    else {
        let agents_at = agent_news::newest(pool, user).await?;
        return Ok(Json(json!({
            "agents": agents_at, "notices": notices_at, "help": help_at, "back": back_at,
            "entries": [], "app": [], "asked": [],
        })));
    };
    let people_back = help_alerts::returned(pool, user, back_since, back_at).await?;
    let came_back = |request: &Value| {
        people_back
            .iter()
            .any(|chat| request["session_id"] == chat.as_str())
    };
    asked_for.retain(|request| asked_at(request) > help_since || came_back(request));
    let notices_back = store.0.returned_notices(back_since, back_at).await?;
    agent_news::mark_looked(pool, user, at()).await?;
    let arrived = agent_news::arrived(pool, user, agents_since, FRESH).await?;
    let agents_at = arrived.last().map_or(agents_since, |(shown, _)| *shown);
    let mut app = Vec::new();
    let mut entries = Vec::new();
    if !arrived.is_empty()
        || notices_at > notices_since
        || !notices_back.is_empty()
        || !asked_for.is_empty()
    {
        let (wanted, _) = choices::read(pool, user).await?;
        // Quiet hours keep back all but what the person lets through, and their own reminders.
        let minute = crate::news::minute(&store.0, user, at()).await?;
        asked_for.retain(|request| {
            wanted.popup(choices::HELP, request["agent"]["id"].as_str())
                && (came_back(request) || !wanted.quiet(choices::HELP, minute))
        });
        let wanted_entries = arrived
            .into_iter()
            .map(|(_, entry)| entry)
            .filter(|entry| {
                wanted.popup(&entry.kind, Some(&entry.agent_id))
                    && (entry.reminded || !wanted.quiet(&entry.kind, minute))
            })
            .collect();
        entries = readable(store, user, wanted_entries).await?;
        let new = |id: i64, kind: &str| {
            (notices_back.contains(&id) || (id > notices_since && !wanted.quiet_at(minute)))
                && choices::type_of_notice(kind).is_none_or(|kind| wanted.popup(kind, None))
        };
        if unread.iter().any(|(id, kind)| new(*id, kind)) {
            let page = store.0.notices().await?;
            app = page["notices"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|notice| {
                    notice["read_at"].is_null()
                        && new(
                            notice["id"].as_i64().unwrap_or_default(),
                            notice["kind"].as_str().unwrap_or_default(),
                        )
                })
                .take(usize::try_from(FRESH).unwrap_or(0))
                .cloned()
                .collect();
            app.reverse();
        }
    }
    Ok(Json(json!({
        "agents": agents_at, "notices": notices_at.max(notices_since),
        "help": help_at.max(help_since), "back": back_at, "entries": entries, "app": app, "asked": asked_for,
    })))
}

/// Marks one entry (`{"id": n}`), an agent's (`{"agent": id}`) or all (`{}`) as read.
pub(crate) async fn read(Extension(app): Extension<App>, Json(body): Json<Value>) -> Api {
    read_in(&app.store, app.identity.as_deref(), &body).await
}

async fn read_in(store: &Store, identity: Option<&Identity>, body: &Value) -> Api {
    let user = own_sign_in(identity)?;
    let which = match (&body["id"], &body["agent"], &body["event"]) {
        (Value::Null, Value::Null, Value::Null) => Which::All,
        (Value::Null, Value::String(agent), Value::Null) => Which::Agent(agent),
        (Value::Null, Value::Null, Value::String(event)) => Which::One(Named::of_event(event)),
        (id, Value::Null, Value::Null) => Which::One(Named::Id(
            id.as_i64().ok_or_else(|| bad("Invalid notification"))?,
        )),
        _ => return Err(bad("Name an id, an event or an agent")),
    };
    let marked = agent_news::mark_read(&store.0.core.app_pool, user, which, at()).await?;
    Ok(Json(json!({"marked": marked})))
}

/// Puts one away for `minutes`: an agent's entry (`{"id": n}`), one of the app's own
/// (`{"notice": n}`), the request for a person in a chat (`{"chat": id}`), or what a device knows
/// as `{"event": id}`.
pub(crate) async fn later(Extension(app): Extension<App>, Json(body): Json<Value>) -> Api {
    later_in(&app.store, app.identity.as_deref(), &body).await
}

async fn later_in(store: &Store, identity: Option<&Identity>, body: &Value) -> Api {
    let user = own_sign_in(identity)?;
    let named = ["id", "notice", "chat", "event"];
    let mut given = named.into_iter().filter(|name| !body[*name].is_null());
    let (Some(name), None) = (given.next(), given.next()) else {
        return Err(bad("Name an id, a notice, a chat or an event"));
    };
    let minutes = body["minutes"]
        .as_i64()
        .filter(|minutes| LATER.contains(minutes))
        .ok_or_else(|| bad("minutes is between 1 and 10080"))?;
    let now = at();
    let until = now + minutes * 60;
    let pool = &store.0.core.app_pool;
    let put = match (name, body[name].as_i64(), body[name].as_str()) {
        ("id", Some(id), _) => agent_news::remind(pool, user, Named::Id(id), until, now).await?,
        ("notice", Some(id), _) => store.0.put_notice_away(id, until).await?,
        ("chat", _, Some(chat)) => help_alerts::put_away(pool, user, chat, until).await?,
        ("event", _, Some(event)) => match help::chat_of(pool, user, event).await? {
            Some(chat) => help_alerts::put_away(pool, user, &chat, until).await?,
            None => agent_news::remind(pool, user, Named::of_event(event), until, now).await?,
        },
        _ => return Err(bad("Invalid notification")),
    };
    if !put {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "This notification is no longer there".into(),
        ));
    }
    Ok(Json(json!({"remind_at": until})))
}

pub(crate) async fn choices(Extension(app): Extension<App>) -> Api {
    choices_in(&app.store, app.identity.as_deref()).await
}

async fn choices_in(store: &Store, identity: Option<&Identity>) -> Api {
    let user = own_sign_in(identity)?;
    let (choices, revision) = choices::read(&store.0.core.app_pool, user).await?;
    answer(store, user, &choices, revision).await
}

/// The choices as the page reads them, with the time zone quiet hours count in and whether they
/// hold now.
async fn answer(store: &Store, user: &str, choices: &Choices, revision: i64) -> Api {
    let profile = store.0.user_profile(user).await?;
    let zone = profile
        .as_ref()
        .and_then(|profile| profile["time_zone"].as_str());
    let minute = webagent_accounts::minute_of_day(zone.unwrap_or(""), at());
    let mut answer = choices.view();
    answer["time_zone"] = json!(zone);
    answer["quiet_now"] = json!(choices.quiet_at(minute));
    answer["revision"] = json!(revision);
    answer["known"] = choices::types_view();
    answer["defaults"] = choices::defaults_view();
    Ok(Json(answer))
}

/// Saves `{"revision", "types", "agents", "stay", "sound", "quiet",
/// "lock_approve"}` over the revision it was read at.
pub(crate) async fn save(Extension(app): Extension<App>, Json(body): Json<Value>) -> Api {
    save_in(&app.store, app.identity.as_deref(), &body).await
}

async fn save_in(store: &Store, identity: Option<&Identity>, body: &Value) -> Api {
    let user = own_sign_in(identity)?;
    let over = body["revision"]
        .as_i64()
        .ok_or_else(|| bad("revision is required"))?;
    let choices = Choices::parse(body).map_err(|error| bad(&error.to_string()))?;
    let saved = choices::write(&store.0.core.app_pool, user, &choices, over).await?;
    let revision =
        saved.ok_or_else(|| conflict("These choices were changed elsewhere. Load them again."))?;
    answer(store, user, &choices, revision).await
}

#[cfg(test)]
#[path = "news_routes_tests.rs"]
mod tests;
