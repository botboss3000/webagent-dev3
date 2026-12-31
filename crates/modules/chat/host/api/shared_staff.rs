//! Asking staff of the agent into a chat, staff coming in, and the chats they may join
//! (docs/shared-conversations.md). What changes together is one transaction in
//! `store/staff.rs`; here is who may do it, and what follows in the application database.
use super::shared_chat::{access, no_access, record, refuse, stop_work_of, NoChoices};
use super::*;
use crate::shared_chat::{self, AccessKind, SessionAccess};
use crate::store::session::ChatSessionStoreExt;
use crate::store::shared_chat::{is_guest, shown_name, PersonChange, SharedSessionStoreExt};
use crate::store::staff::{self, own_name, staff_name, Ask, Asked, Ended, Ending};
use axum::Extension;
use webagent_access::chat_people;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_chat::help::{self, HelpRefused, HelpRequest, HelpStatus};
use webagent_chat_host_storage::help_alerts;
use webagent_chat_host_storage::shared_chat::settings;
use webagent_chat_host_storage::SharedChatStore;

/// Rows on a page of the chats staff may join, and the most one page gives.
const PAGE: u32 = 25;
const PAGE_MAX: u32 = 50;
/// Pages of the directory read for one page of the list: most chats of an agent are private.
const INNER_PAGES: usize = 4;
/// Most requests listed.
const REQUESTS: i64 = 100;

type Answer = Result<Response, ApiError>;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AskBody {
    client_request_id: String,
    /// The chat's owner lets the team into this chat with the request.
    #[serde(default)]
    open: bool,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct AnswerBody {
    request_id: String,
    allow: bool,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct CloseBody {
    request_id: String,
}
#[derive(serde::Deserialize)]
struct Page {
    before: Option<String>,
    limit: Option<u32>,
}

fn owner_only() -> Response {
    let text = "Only the chat owner can let the team into this chat";
    refuse(StatusCode::FORBIDDEN, "owner_only", text)
}
fn changed() -> Response {
    refuse(StatusCode::CONFLICT, "changed", "This request changed")
}
fn no_staff() -> Response {
    let text = "Nobody from the team can be reached";
    refuse(StatusCode::CONFLICT, "no_staff", text)
}
fn help_off() -> Response {
    let text = "This agent's chats cannot ask for a person";
    refuse(StatusCode::CONFLICT, "help_off", text)
}

/// The chat's newest request as the owner's database has it.
pub(super) async fn request_of(store: &Store, sid: &str) -> Result<Option<HelpRequest>> {
    let document = store.get(&format!("shared_help:{sid}")).await?;
    Ok(document.as_ref().and_then(HelpRequest::read))
}

/// Whether staff may join the chat now.
pub(super) async fn open_now(store: &Store, sid: &str, session: &Value) -> Result<bool> {
    let request = request_of(store, sid).await?;
    let open_days = settings().help_open_days;
    Ok(session["designer_hidden"] != true
        && help::staff_may_join(session, request.as_ref(), open_days, crate::now()))
}

/// Moves what the change staged to the application database now; the relay does it anyway.
pub(super) async fn relay(store: &Store) {
    if let Err(error) = store.relay_notifications().await {
        tracing::warn!(%error, "Relay after a change of a chat's staff deferred");
    }
}

/// Ends open request `request` of chat `sid`; see `staff::end_request`. The caller holds the gate
/// and, once it let go of it, stops what the people who went out still have running
/// ([`stop_work_of`]); access refuses that work already.
async fn end(
    app: &App,
    store: &Store,
    sid: &str,
    request: &str,
    ending: Ending<'_>,
) -> Result<Option<Ended>> {
    let owner_name = shown_name(&app.store, store.current_user_id()).await?;
    let ended = staff::end_request(store, sid, request, ending, &owner_name).await?;
    if let Some(ended) = &ended {
        for person in &ended.out {
            // Somebody who also joined by a link does not stay by it.
            app.store.shared_leave(sid, person, false).await?;
        }
        relay(store).await;
    }
    Ok(ended)
}

/// Ends request `request` of chat `sid` of `owner` when its time ran out, or when it was taken and
/// nobody in the chat is staff any more: staff leave a private chat, and what they had running
/// there stops. Otherwise nothing changes. For the hourly pass, and for a reader who finds the
/// chat like this; it takes the gate itself.
pub(crate) async fn end_ran_out(app: &App, owner: &str, sid: &str, request: &str) -> Result<()> {
    let guard = app.gate.lock().await;
    let Some((_, agent, _)) = app.store.shared_standing(sid, owner).await? else {
        return Ok(());
    };
    let store = app.store.for_user(owner).await?;
    let ended = end(app, &store, sid, request, Ending::ByItself).await?;
    // Stopping a run takes the gate itself.
    drop(guard);
    if let Some(ended) = ended {
        stop_work_of(app, owner, &agent, sid, &ended.out)
            .await
            .map_err(|error| anyhow!(error.1))?;
        crate::wake::notify(app).await;
    }
    Ok(())
}

/// Whether `request` should have ended by itself; `former`: marked staff who are staff no more.
fn is_over(session: &Value, request: &HelpRequest, former: &[String]) -> bool {
    request
        .ran_out(session, settings().help_open_days, crate::now())
        .is_some()
        || (request.status == HelpStatus::Taken
            && staff::marked(session)
                .iter()
                .all(|user| former.contains(user)))
}

/// The chat's record, its request and those marked as staff who are staff no more.
async fn standing(
    store: &Store,
    sid: &str,
) -> Result<(Value, Option<HelpRequest>, Vec<String>), ApiError> {
    let session = record(store, sid).await?;
    let request = request_of(store, sid).await?;
    let former = if staff::marked(&session).is_empty() {
        Vec::new()
    } else {
        staff::former(store, sid).await?
    };
    Ok((session, request, former))
}

/// The part of `view=news` about help and staff in chat `sid` of `store`, for the reader with
/// `rights`: the chat's record, the id of a request that stands, how many of the team are in the
/// chat, and whether others are in it or a person is asked for. It only reads: a request whose
/// time ran out counts as ended and is ended elsewhere.
pub(super) async fn news(
    store: &Store,
    rights: &SessionAccess,
) -> Result<(Value, Option<String>, usize, bool), ApiError> {
    let (session, request, former) = standing(store, &rights.session_id).await?;
    let help = request
        .filter(|request| {
            matches!(request.status, HelpStatus::Pending | HelpStatus::Taken)
                && !is_over(&session, request, &former)
        })
        .map(|request| request.id);
    let staff = staff::marked(&session)
        .iter()
        .filter(|user| **user != rights.actor_id && !former.contains(user))
        .count();
    let joined = session["people"]["members"]
        .as_object()
        .is_some_and(|members| {
            members.keys().any(|user| {
                *user != rights.owner_id
                    && !former.contains(user)
                    && chat_people::is_joined(&session, user)
            })
        });
    let open = help.is_some() || staff > 0 || joined || !rights.is_owner();
    Ok((session, help, staff, open))
}

/// The chat's record, its request and those marked as staff who are staff no more, for a reader:
/// a request that should have ended is ended first.
pub(super) async fn settled_chat(
    app: &App,
    store: &Store,
    sid: &str,
) -> Result<(Value, Option<HelpRequest>, Vec<String>), ApiError> {
    let (session, request, former) = standing(store, sid).await?;
    let Some(over) = request
        .as_ref()
        .filter(|request| is_over(&session, request, &former))
    else {
        return Ok((session, request, former));
    };
    end_ran_out(app, store.current_user_id(), sid, &over.id).await?;
    let session = record(store, sid).await?;
    Ok((session, request_of(store, sid).await?, former))
}

/// The request as somebody in the chat reads it: the reason for the owner and staff only, and what
/// the agent asks of the owner for the owner alone.
pub(super) async fn shown_request(
    app: &App,
    rights: &SessionAccess,
    request: Option<&HelpRequest>,
) -> Result<Value> {
    let Some(request) =
        request.filter(|request| rights.is_owner() || request.status != HelpStatus::Asking)
    else {
        return Ok(json!({"status":"none"}));
    };
    let taken_by = match request.taken_by.as_deref() {
        Some(user) => json!({"user_id":user,"display_name":own_name(&app.store, user).await?}),
        None => Value::Null,
    };
    let told = rights.is_owner() || rights.kind == AccessKind::Staff;
    Ok(json!({
        "id": request.id,
        "status": request.status,
        "requested_by": request.requested_by,
        "requested_at": request.requested_at,
        "reason": request.reason.as_ref().filter(|_| told),
        "opened_private": request.opened_private,
        "taken_by": taken_by,
        "taken_at": request.taken_at,
    }))
}

/// Whether `rights` may end `request`: the chat's owner, who took it, and who asked while nobody did.
fn may_close(rights: &SessionAccess, request: &HelpRequest) -> bool {
    let actor = rights.actor_id.as_str();
    match request.status {
        HelpStatus::Asking => rights.is_owner(),
        HelpStatus::Pending => rights.is_owner() || request.requested_by == actor,
        HelpStatus::Taken => rights.is_owner() || request.taken_by.as_deref() == Some(actor),
        _ => false,
    }
}

/// What the chat page says about the team behind the agent. The same for everybody in the chat but
/// for what the reader may do, which holds nothing only staff may know.
pub(super) async fn team(
    app: &App,
    rights: &SessionAccess,
    session: &Value,
    request: Option<&HelpRequest>,
    help_on: bool,
) -> Result<Value> {
    let hidden = session["designer_hidden"] == true;
    let (actor, owner) = (rights.actor_id.as_str(), rights.owner_id.as_str());
    let available = !hidden
        && help_alerts::anybody_to_alert(&app.store, &rights.agent_id, actor, owner).await?;
    let private = session["conversation_privacy"] != "operator_reviewable";
    let closed = chat_people::staff_closed(session);
    let open_days = settings().help_open_days;
    let can_ask = available && help_on && rights.kind != AccessKind::Staff;
    Ok(json!({
        "available": available,
        "may_join": !hidden && help::staff_may_join(session, request, open_days, crate::now()),
        "closed": closed,
        "private": private,
        "can_ask": can_ask,
        "may_open": can_ask && (rights.is_owner() || (!private && !closed)),
        "can_close": request.is_some_and(|request| may_close(rights, request)),
        "open_days": open_days,
    }))
}

/// Asks for staff in chat `sid` of `store` with `ask`, whose recipients are worked out here. It
/// takes no lock of the app, so a run may call it; what staff who go out with an old request had
/// running ends by itself, as access refuses it.
async fn ask_staff(app: &App, store: &Store, sid: &str, ask: Ask<'_>) -> Result<Asked> {
    let owner = store.current_user_id();
    let Some((_, agent, _)) = app.store.shared_standing(sid, owner).await? else {
        return Ok(Asked::NoStaff);
    };
    // One that should have ended does not stand in the way of a new one.
    if let Some(open) = request_of(store, sid)
        .await?
        .filter(|request| request.status.is_open())
    {
        end(app, store, sid, &open.id, Ending::ByItself).await?;
    }
    let recipients = help_alerts::recipients(&app.store, &agent, ask.actor, owner).await?;
    let ask = Ask {
        recipients: &recipients,
        ..ask
    };
    let asked = staff::ask(store, sid, &ask).await?;
    relay(store).await;
    Ok(asked)
}

/// The agent asks for a person in the run of `actor`: call `call` of run `run` in chat `sid` of
/// `store`. `outcome` is `alerted`, `waiting_for_user` (the chat's owner is asked first), `joined`
/// (a team member is in already), `no_staff` or `too_many`; `status` is the open request's.
pub(crate) async fn agent_asks(
    app: &App,
    sid: &str,
    actor: &str,
    call: &str,
    run: &str,
    reason: &str,
) -> Result<Value> {
    let ask = Ask {
        actor,
        request: call,
        agent: Some((run, reason)),
        open: false,
        recipients: &[],
    };
    let asked = match ask_staff(app, &app.store, sid, ask).await {
        Err(error) if error.is::<HelpRefused>() => {
            return Ok(json!({"outcome":"too_many","status":null}))
        }
        asked => asked?,
    };
    crate::wake::notify(app).await;
    let Asked::Request(request) = asked else {
        return Ok(json!({"outcome":"no_staff","status":null}));
    };
    let outcome = match request.status {
        HelpStatus::Asking => "waiting_for_user",
        HelpStatus::Taken => "joined",
        _ => "alerted",
    };
    Ok(json!({"outcome":outcome,"status":request.status}))
}

async fn ask(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(body): Json<AskBody>,
) -> Answer {
    if body.client_request_id.is_empty() || body.client_request_id.len() > 128 {
        return Err(bad("Request ID required"));
    }
    let _guard = app.gate.lock().await;
    let rights = access(&app, &sid).await?;
    if !shared_chat::policy(&app.store, &rights.agent_id)
        .await?
        .help
    {
        return Ok(help_off());
    }
    if rights.kind == AccessKind::Staff {
        return Ok(owner_only());
    }
    let store = app.store.for_user(&rights.owner_id).await?;
    let ask = Ask {
        actor: &rights.actor_id,
        request: &body.client_request_id,
        agent: None,
        open: body.open,
        recipients: &[],
    };
    let request = match ask_staff(&app, &store, &sid, ask).await {
        Ok(Asked::Request(request)) => request,
        Ok(Asked::NeedsConsent) => {
            let text = "Staff cannot join this chat unless you let them in";
            return Ok(refuse(StatusCode::CONFLICT, "needs_consent", text));
        }
        Ok(Asked::OwnerOnly) => return Ok(owner_only()),
        Ok(Asked::NoStaff) => return Ok(no_staff()),
        Err(error) => {
            return match error.downcast_ref::<HelpRefused>() {
                Some(refused) => Ok(refuse(
                    StatusCode::TOO_MANY_REQUESTS,
                    "too_many_help_requests",
                    &refused.to_string(),
                )),
                None => Err(error.into()),
            }
        }
    };
    crate::wake::notify(&app).await;
    let help = shown_request(&app, &rights, Some(&request)).await?;
    Ok(Json(json!({"help":help})).into_response())
}

/// The chat's owner answers what the agent asked: whether staff may come in.
async fn answer(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(body): Json<AnswerBody>,
) -> Answer {
    let _guard = app.gate.lock().await;
    let rights = access(&app, &sid).await?;
    if !rights.is_owner() {
        return Ok(owner_only());
    }
    let store = app.store.for_user(&rights.owner_id).await?;
    let request = body.request_id.as_str();
    // Too late: it ends here instead.
    if end(&app, &store, &sid, request, Ending::ByItself)
        .await?
        .is_some()
    {
        crate::wake::notify(&app).await;
        return Ok(changed());
    }
    let mut recipients = Vec::new();
    if body.allow {
        let asking = |open: &HelpRequest| open.id == request && open.status == HelpStatus::Asking;
        if !request_of(&store, &sid)
            .await?
            .is_some_and(|open| asking(&open))
        {
            return Ok(changed());
        }
        let (agent, owner) = (rights.agent_id.as_str(), rights.owner_id.as_str());
        if !shared_chat::policy(&app.store, agent).await?.help {
            return Ok(help_off());
        }
        recipients = help_alerts::recipients(&app.store, agent, owner, owner).await?;
        if recipients.is_empty() {
            return Ok(no_staff());
        }
    }
    let allowed = body.allow.then_some(recipients.as_slice());
    let Some(answered) = staff::answer(&store, &sid, request, allowed).await? else {
        return Ok(changed());
    };
    relay(&store).await;
    crate::wake::notify(&app).await;
    let help = shown_request(&app, &rights, Some(&answered)).await?;
    Ok(Json(json!({"help":help})).into_response())
}

/// Closes or cancels the chat's open request. A private chat opened for it is private again, and
/// staff are out of it.
async fn close(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(body): Json<CloseBody>,
) -> Answer {
    let guard = app.gate.lock().await;
    let rights = access(&app, &sid).await?;
    let store = app.store.for_user(&rights.owner_id).await?;
    let Some(open) = request_of(&store, &sid).await?.filter(|open| {
        open.id == body.request_id
            && open.status.is_open()
            && (rights.is_owner() || open.status != HelpStatus::Asking)
    }) else {
        return Ok(changed());
    };
    if !may_close(&rights, &open) {
        let text = "Only the chat owner or whoever took this request can close it";
        return Ok(refuse(StatusCode::FORBIDDEN, "owner_only", text));
    }
    let by = Ending::By(&rights.actor_id);
    let Some(ended) = end(&app, &store, &sid, &open.id, by).await? else {
        return Ok(changed());
    };
    // Stopping a run takes the gate itself.
    drop(guard);
    let (owner, agent) = (&rights.owner_id, &rights.agent_id);
    stop_work_of(&app, owner, agent, &sid, &ended.out).await?;
    crate::wake::notify(&app).await;
    let help = shown_request(&app, &rights, Some(&ended.request)).await?;
    Ok(Json(json!({"help":help})).into_response())
}

/// A chat of somebody else as staff `user` who may join it now, or is in it, finds it.
struct Joinable {
    owner: String,
    agent: String,
    store: Store,
    session: Value,
    request: Option<HelpRequest>,
}
/// The chat `sid` for `user` when they are staff of its agent and it is open to staff now. The one
/// refusal for everybody else and every other chat, so a chat id tells nothing.
async fn joinable(app: &App, sid: &str, user: &str) -> Result<Joinable, ApiError> {
    let (owner, agent, _) = app
        .store
        .shared_standing(sid, user)
        .await?
        .filter(|(owner, _, _)| owner != user)
        .ok_or_else(no_access)?;
    // A right that cannot be read is none.
    let live = app.store.live_access(user, &agent).await;
    let staff = shared_chat::staff(&app.store, user, &agent).await;
    if !live.is_ok_and(|live| live.admitted())
        || !matches!(staff, Ok(true))
        || app.store.refuse_test_mix(&owner, user).await.is_err()
    {
        return Err(no_access());
    }
    let store = app.store.for_user(&owner).await?;
    let session = record(&store, sid).await?;
    let request = request_of(&store, sid).await?;
    if !open_now(&store, sid, &session).await? {
        return Err(no_access());
    }
    Ok(Joinable {
        owner,
        agent,
        store,
        session,
        request,
    })
}
/// The chat's owner as staff see them before they join; `None` without a name, never an id.
async fn person(store: &Store, owner: &str) -> Result<Option<String>> {
    let Some(name) = own_name(store, owner).await? else {
        return Ok(None);
    };
    Ok(Some(chat_people::shown_as(
        &name,
        is_guest(store, owner).await?,
    )))
}
/// What staff read before they join: whose chat it is, never what is in it. Changes nothing.
async fn preview(Extension(app): Extension<App>, Path(sid): Path<String>) -> Api {
    let user = shared_chat::actor(&app);
    let chat = joinable(&app, &sid, user).await?;
    let open_days = settings().help_open_days;
    let request = chat.request.filter(|request| {
        matches!(request.status, HelpStatus::Pending | HelpStatus::Taken)
            && request
                .ran_out(&chat.session, open_days, crate::now())
                .is_none()
    });
    Ok(Json(json!({
        "agent": {"id":chat.agent,"name":help_alerts::agent_name(&app.store, &chat.agent).await?},
        "person": person(&app.store, &chat.owner).await?,
        "request": request.map(|request| {
            json!({"id":request.id,"status":request.status,"requested_at":request.requested_at})
        }),
        "in_chat": chat.session["operator_joined"][user] == true,
        "private": chat.session["conversation_privacy"] != "operator_reviewable",
    })))
}
/// How staff came in.
pub(super) enum Came {
    In {
        /// They were in already.
        already: bool,
    },
    /// The chat has its number of people.
    Full,
}
/// `user`, who is staff of the agent, comes into the chat of `store` if it is open to them;
/// otherwise nothing is written and the answer is "not found".
pub(super) async fn come_in(
    app: &App,
    store: &Store,
    session: &Value,
    sid: &str,
    user: &str,
) -> Result<Came, ApiError> {
    let mut inside: std::collections::HashSet<String> =
        staff::marked(session).into_iter().collect();
    for row in app.store.shared_participants(sid).await? {
        inside.extend(row["user_id"].as_str().map(str::to_owned));
    }
    // The owner is among them and takes no place.
    if !inside.contains(user) && inside.len() > settings().people_per_chat as usize {
        return Ok(Came::Full);
    }
    let name = staff_name(&app.store, user).await?;
    let owner_name = shown_name(&app.store, store.current_user_id()).await?;
    let came = store
        .publish_shared_change(
            sid,
            user,
            &name,
            chat_people::STAFF,
            &owner_name,
            PersonChange::StaffJoined,
        )
        .await
        .map_err(|error| {
            if error.is::<staff::NotOpenToStaff>() {
                no_access()
            } else {
                error.into()
            }
        })?;
    relay(store).await;
    crate::wake::notify(app).await;
    Ok(Came::In { already: !came })
}
async fn join(
    Extension(app): Extension<App>,
    Path(sid): Path<String>,
    Json(NoChoices {}): Json<NoChoices>,
) -> Answer {
    let _guard = app.gate.lock().await;
    let user = shared_chat::actor(&app);
    let chat = joinable(&app, &sid, user).await?;
    Ok(
        match come_in(&app, &chat.store, &chat.session, &sid, user).await? {
            Came::In { already } => Json(json!({"joined":true,"already":already})).into_response(),
            Came::Full => refuse(StatusCode::CONFLICT, "chat_full", "This chat is full"),
        },
    )
}

/// Which list a chat's row is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum List {
    /// Chats where somebody waits for staff.
    Requests,
    /// Every other chat staff may join.
    Chats,
}
/// The row of chat `sid` of `owner` for staff member `user`, `None` when it is not for that list
/// or not for them. No title: it is made from what the person wrote.
async fn row(
    app: &App,
    user: &str,
    owner: &str,
    sid: &str,
    list: List,
) -> Result<Option<(u64, Value)>> {
    if owner == user || app.store.refuse_test_mix(owner, user).await.is_err() {
        return Ok(None);
    }
    let store = app.store.for_user(owner).await?;
    let Some(session) = store.get(&format!("session:{sid}")).await? else {
        return Ok(None);
    };
    let (open_days, now) = (settings().help_open_days, crate::now());
    let request = request_of(&store, sid).await?;
    if session["designer_hidden"] == true
        || session["module_silent"] == true
        || !help::staff_may_join(&session, request.as_ref(), open_days, now)
    {
        return Ok(None);
    }
    let request = request.filter(|request| {
        matches!(request.status, HelpStatus::Pending | HelpStatus::Taken)
            && request.ran_out(&session, open_days, now).is_none()
    });
    let waits = request
        .as_ref()
        .is_some_and(|request| request.status == HelpStatus::Pending);
    if waits != (list == List::Requests) {
        return Ok(None);
    }
    if request.is_none() && !store.session_has_content(sid).await? {
        return Ok(None);
    }
    let started = session["created_at"].as_u64().unwrap_or(0);
    Ok(Some((
        started,
        json!({
            "session_id": sid,
            "person": person(&app.store, owner).await?,
            "started_at": started,
            "last_active_at": session["last_active_at"].as_u64().unwrap_or(started),
            "in_chat": session["operator_joined"][user] == true,
            "request": request.map(|request| json!({
                "id": request.id,
                "status": request.status,
                "requested_at": request.requested_at,
                "reason": request.reason,
            })),
        }),
    )))
}
/// The people waiting for staff of agent `agent` and the chats staff may join, newest first.
async fn list(
    Extension(app): Extension<App>,
    Path(agent): Path<String>,
    Query(asked): Query<Page>,
) -> Api {
    let user = shared_chat::actor(&app);
    // An agent that is not there and one the person is no staff of answer alike.
    let staff = matches!(app.store.live_access(user, &agent).await, Ok(live) if live.agent_enabled)
        && matches!(shared_chat::staff(&app.store, user, &agent).await, Ok(true));
    if !staff {
        return Err(no_access());
    }
    let limit = asked.limit.unwrap_or(PAGE).clamp(1, PAGE_MAX) as usize;
    let mut cursor = match asked.before.as_deref() {
        None => i64::MAX,
        Some(text) => text
            .parse::<i64>()
            .ok()
            .filter(|cursor| *cursor > 0)
            .ok_or_else(|| bad("This page of the list does not exist"))?,
    };
    // One account that cannot be read does not take the list away.
    let read = |found: Result<Option<(u64, Value)>>| match found {
        Ok(row) => row,
        Err(error) => {
            tracing::warn!(%error, "A chat could not be listed for staff");
            None
        }
    };
    let mut requests = Vec::new();
    if asked.before.is_none() {
        let waiting =
            webagent_notifications::help_alerts::for_agent(&app.store.app_pool, &agent, REQUESTS)
                .await?;
        for chat in waiting {
            let (owner, sid) = (&chat.owner_id, &chat.session_id);
            let found = row(&app, user, owner, sid, List::Requests).await;
            requests.extend(read(found).map(|(_, row)| row));
        }
    }
    let mut chats: Vec<(u64, Value)> = Vec::new();
    let mut next = None;
    let rows = i64::try_from(limit).map_err(anyhow::Error::from)?;
    'pages: for _ in 0..INNER_PAGES {
        let page = app.store.shared_agent_page(&agent, cursor, rows).await?;
        let last = page.len() < limit;
        for (at, sid, owner) in page {
            cursor = at;
            chats.extend(read(row(&app, user, &owner, &sid, List::Chats).await));
            if chats.len() == limit {
                next = Some(cursor.to_string());
                break 'pages;
            }
        }
        next = (!last).then(|| cursor.to_string());
        if last {
            break;
        }
    }
    chats.sort_by_key(|(started, _)| std::cmp::Reverse(*started));
    let chats: Vec<Value> = chats.into_iter().map(|(_, row)| row).collect();
    Ok(Json(json!({"requests":requests,"chats":chats,"next":next})))
}

pub(super) fn router() -> Router<App> {
    Router::new()
        .route("/sessions/{sid}/join", get(preview).post(join))
        .route("/sessions/{sid}/help", post(ask).delete(close))
        .route("/sessions/{sid}/help/answer", post(answer))
        .route("/agents/{id}/shared-sessions", get(list))
}
