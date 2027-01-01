//! Agent Management's session and sub agent tools over owner-private conversations and
//! normal owning API admission. Starting and messaging sessions stay in session
//! messaging, which calls [`in_scope`], [`allow_delegation`] and [`spawn_limits`] here.
use std::collections::{HashMap, HashSet};

use crate::{Call, NativeHost};
use anyhow::{anyhow, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use webagent_access::authority::LiveAccess;
use webagent_access::personal_reach::PersonalReach;
use webagent_access::storage::Repository;
use webagent_chat::followup::{JOINED_AFTER, JOINED_BEFORE};
use webagent_host_core::{digest, key, StoreCore};

/// Settings key of the ability that owns these tools.
const ABILITY: &str = "agent_management";

#[path = "../list_delegatable_agents/list_delegatable_agents.rs"]
mod list_delegatable_agents;
#[path = "../list_sessions/list_sessions.rs"]
mod list_sessions;
#[path = "../promote_spawn/promote_spawn.rs"]
mod promote_spawn;
#[path = "../read_session/read_session.rs"]
mod read_session;
#[path = "../run_optimizer/run_optimizer.rs"]
mod run_optimizer;
#[path = "../search_sessions/search_sessions.rs"]
mod search_sessions;
#[path = "../start_spawn/start_spawn.rs"]
mod start_spawn;
#[path = "../stop_session/stop_session.rs"]
mod stop_session;

pub use promote_spawn::require_child;
pub use read_session::position;
pub use start_spawn::spawn_limits;

/// Whether this family executes `name`; the start and messaging tools in [`TOOLS`] run
/// through session messaging.
#[must_use]
pub fn owns(name: &str) -> bool {
    matches!(
        name,
        "list_sessions"
            | "read_session"
            | "search_sessions"
            | "stop_session"
            | "list_delegatable_agents"
            | "run_optimizer"
            | "promote_spawn"
    )
}

/// Tools this adapter executes; their schemas live in the ability's `tools/<tool>/<tool>.tool.json`.
pub const TOOLS: &[&str] = &[
    "start_spawn",
    "start_session",
    "delegate_to_agent",
    "message_session",
    "list_sessions",
    "read_session",
    "search_sessions",
    "stop_session",
    "list_delegatable_agents",
    "promote_spawn",
    "run_optimizer",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    session_id: Option<String>,
    from: Option<usize>,
    to: Option<usize>,
    all: Option<bool>,
    after: Option<String>,
    detail: Option<String>,
    cursor: Option<usize>,
    limit: Option<usize>,
    query: Option<String>,
    role: Option<String>,
    prompt: Option<String>,
    purpose: Option<String>,
    name: Option<String>,
    description: Option<String>,
    instructions: Option<String>,
    find: Option<String>,
}
/// Argument types of this family's tools, checked against their tool.json by the crate test.
pub const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] = &[
    webagent_abilities::argument_type!("list_delegatable_agents", Args),
    webagent_abilities::argument_type!("list_sessions", Args),
    webagent_abilities::argument_type!("promote_spawn", Args),
    webagent_abilities::argument_type!("read_session", Args),
    webagent_abilities::argument_type!("run_optimizer", Args),
    webagent_abilities::argument_type!("search_sessions", Args),
    webagent_abilities::argument_type!("stop_session", Args),
];

/// The access repository bound to `store`'s agent plane.
fn access(store: &StoreCore) -> Repository<'_, StoreCore> {
    Repository::new(
        &store.root,
        &store.app_pool,
        &store.accounts_pool,
        &store.agent_pool,
        &store.agent_id,
        &store.user_id,
        store,
    )
}

/// `user`'s live access to `agent`, as the root store's `live_access` resolves it.
async fn live_access(host: &dyn NativeHost, user: &str, agent: &str) -> Result<LiveAccess> {
    webagent_access::authority::validate_live_access(user, agent)?;
    let store = host.agent_store(agent).await?;
    access(&store).live_access(user, agent).await
}

/// `user`'s authority over `agent`, as the root store's `agent_authority` resolves it.
async fn agent_authority(host: &dyn NativeHost, user: &str, agent: &str) -> Result<Value> {
    let store = host.agent_store(agent).await?;
    access(&store).agent_authority(user, agent).await
}

/// What session `sid`'s agent may reach of the person's other chats and agents
/// ([`PersonalReach`]): everything on their own or an administrator's agent, otherwise only
/// what belongs to agents of the same owner.
pub async fn reach(host: &dyn NativeHost, sid: &str) -> Result<PersonalReach> {
    Ok(crate::personal_reach(host, sid).await?.0)
}

/// Whether `agent` is admitted for the storage owner and within `reach`. The chats that are
/// shared are left out one by one ([`shared`]).
async fn private_admitted(
    host: &dyn NativeHost,
    reach: &PersonalReach,
    agent: &str,
) -> Result<bool> {
    let access = live_access(host, host.store().current_user_id(), agent).await?;
    Ok(access.admitted() && reach.admits(Some(&access.agent_owner_id)))
}

/// The person's chats somebody else has joined: one statement for a whole list.
async fn joined_chats(host: &dyn NativeHost) -> Result<HashSet<String>> {
    let store = host.store();
    webagent_chat::shared::DirectoryRepository::new(&store.app_pool, store)
        .joined_chats(store.current_user_id())
        .await
}

/// Whether somebody else is or wrote in `session`: one of the `joined` chats, or by its record.
fn shared(session: &Value, joined: &HashSet<String>) -> bool {
    session["id"].as_str().is_some_and(|id| joined.contains(id))
        || webagent_access::chat_people::others_involved(session)
}

/// Whether session `sid`'s agent may act on `agent` for the person: its owner is within the
/// session's [`reach`]. Agent requests of Agent Management check this before they run.
pub async fn agent_in_reach(host: &dyn NativeHost, sid: &str, agent: &str) -> Result<bool> {
    crate::agent_owner_in_reach(host, &reach(host, sid).await?, agent).await
}

/// Session `target` of the person when session `sid`'s agent may reach it: an active or
/// archived session whose agent's owner is within [`reach`]. Unlike [`in_scope`] it does not
/// apply the agent's session scope; watching a session uses it.
pub async fn session_in_reach(host: &dyn NativeHost, sid: &str, target: &str) -> Result<()> {
    owner_required(host)?;
    Uuid::parse_str(target)?;
    let session = host
        .store()
        .get(&key("session", target))
        .await?
        .filter(|s| matches!(s["status"].as_str(), Some("active" | "archived")))
        .ok_or_else(|| anyhow!("invalid_arguments: Session unavailable"))?;
    if hidden(&session) && !knows_hidden(host, sid, &session).await? {
        return Err(anyhow!("invalid_arguments: Session unavailable"));
    }
    let agent = session["agent_id"].as_str().unwrap_or("shared_default");
    if !agent_in_reach(host, sid, agent).await? {
        return Err(anyhow!("invalid_arguments: Session unavailable"));
    }
    Ok(())
}

/// A chat no list shows. Its id answers like one that never was.
fn hidden(session: &Value) -> bool {
    session["module_silent"] == true || session["designer_hidden"] == true
}

/// Whether session `sid` may name the hidden chat `session` all the same: it is that chat itself
/// or the sub agent of a silent one, which answers its parent.
async fn knows_hidden(host: &dyn NativeHost, sid: &str, session: &Value) -> Result<bool> {
    if session["id"] == sid {
        return Ok(true);
    }
    if session["designer_hidden"] == true {
        return Ok(false);
    }
    let own = host.store().get(&key("session", sid)).await?;
    Ok(own.is_some_and(|own| {
        own["parent_session_id"].is_string() && own["parent_session_id"] == session["id"]
    }))
}

fn owner_required(host: &dyn NativeHost) -> Result<()> {
    if host.actor() != host.store().current_user_id() {
        return Err(anyhow!("Owner-private orchestration required"));
    }
    Ok(())
}

/// Session `sid`'s Agent Management settings and agent.
async fn settings(host: &dyn NativeHost, sid: &str) -> Result<(Value, String)> {
    let (_, visibility, _) = host.ability_controls(sid).await?;
    let agent = host
        .store()
        .get(&key("session", sid))
        .await?
        .and_then(|s| s["agent_id"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "shared_default".into());
    Ok((visibility["settings"][ABILITY].clone(), agent))
}

/// Whether session `sid` may start sessions of other agents. The Default Agent may unless
/// its settings say otherwise.
pub async fn allow_delegation(host: &dyn NativeHost, sid: &str) -> Result<bool> {
    let (settings, agent) = settings(host, sid).await?;
    Ok(webagent_abilities::controls::delegation_allowed(
        &settings, &agent,
    ))
}

/// Whether session `sid` reaches every owner-private session, not only those it started.
async fn owned_scope(host: &dyn NativeHost, sid: &str) -> Result<bool> {
    let (settings, agent) = settings(host, sid).await?;
    Ok(settings["session_scope"]
        .as_str()
        .map_or(agent == "shared_default", |scope| scope == "owned"))
}

/// How `session` relates to session `sid`: its sub agent or a session it started.
fn relation(sid: &str, session: &Value) -> Option<&'static str> {
    if session["parent_session_id"] == sid {
        Some("spawn")
    } else if session["started_by_session_id"] == sid {
        Some("started_here")
    } else {
        None
    }
}

/// Session `target` when session `sid` may reach it: one it started, or with the owned
/// scope any owner-private session. Archived sessions are included for unarchiving.
pub async fn in_scope(host: &dyn NativeHost, sid: &str, target: &str) -> Result<Value> {
    owner_required(host)?;
    Uuid::parse_str(target)?;
    if target == sid {
        return Err(anyhow!("Use the current conversation directly"));
    }
    let session = host
        .store()
        .get(&key("session", target))
        .await?
        .filter(|s| matches!(s["status"].as_str(), Some("active" | "archived")))
        .ok_or_else(|| anyhow!("invalid_arguments: Session unavailable"))?;
    if hidden(&session) && !knows_hidden(host, sid, &session).await? {
        return Err(anyhow!("invalid_arguments: Session unavailable"));
    }
    let agent = session["agent_id"].as_str().unwrap_or("shared_default");
    if !private_admitted(host, &reach(host, sid).await?, agent).await?
        || shared(&session, &joined_chats(host).await?)
    {
        return Err(anyhow!("invalid_arguments: Session unavailable"));
    }
    if relation(sid, &session).is_none() && !owned_scope(host, sid).await? {
        return Err(anyhow!(
            "invalid_arguments: This agent's Agent Management setting lets it reach only chats this \
             conversation started, and this is another one. The agent's owner can change that setting"
        ));
    }
    Ok(session)
}

/// A readable refusal when `name` targets the current session, which errors would hide.
pub(crate) fn own_session_refusal(sid: &str, target: &str, name: &str) -> Option<Value> {
    (target == sid).then(|| json!({"status":"failed","error_kind":"own_session","output":format!(
        "{name} cannot target the current conversation; use search_this_session to find its messages")}))
}

/// Active owner-private sub agents of session `sid`.
pub async fn children(host: &dyn NativeHost, sid: &str) -> Result<Vec<Value>> {
    owner_required(host)?;
    let reach = reach(host, sid).await?;
    let joined = joined_chats(host).await?;
    let mut items = Vec::new();
    for session in host.store().list("session:").await? {
        if session["parent_session_id"] == sid && session["status"] == "active" {
            let agent = session["agent_id"].as_str().unwrap_or("shared_default");
            if !shared(&session, &joined) && private_admitted(host, &reach, agent).await? {
                items.push(session);
            }
        }
    }
    Ok(items)
}

/// The run status of `sid`'s unfinished run, or `idle`. Reads that session's runs only, so
/// however many runs other conversations hold, its live run is still found. Callers pass
/// only sessions their access checks already admitted.
async fn run_status(host: &dyn NativeHost, sid: &str) -> Result<String> {
    Ok(host
        .active_runs_for(sid)
        .await?
        .iter()
        .find(|r| !host.terminal(r["status"].as_str().unwrap_or("")))
        .and_then(|r| r["status"].as_str())
        .unwrap_or("idle")
        .to_owned())
}

/// The active sessions other than `sid` that `sid` may reach, newest first, as list rows
/// without run status, and whether the owned scope applies.
async fn reachable(host: &dyn NativeHost, sid: &str) -> Result<(Vec<Value>, bool)> {
    owner_required(host)?;
    let owned = owned_scope(host, sid).await?;
    let reach = reach(host, sid).await?;
    let joined = joined_chats(host).await?;
    let mut admitted: HashMap<String, bool> = HashMap::new();
    let mut rows = Vec::new();
    for session in host.store().list("session:").await? {
        let id = session["id"].as_str().unwrap_or("");
        if id == sid
            || session["status"] != "active"
            || hidden(&session)
            || shared(&session, &joined)
        {
            continue;
        }
        let relation = relation(sid, &session);
        if relation.is_none() && !owned {
            continue;
        }
        let agent = session["agent_id"]
            .as_str()
            .unwrap_or("shared_default")
            .to_owned();
        let allowed = match admitted.get(&agent) {
            Some(allowed) => *allowed,
            None => {
                let allowed = private_admitted(host, &reach, &agent).await?;
                admitted.insert(agent.clone(), allowed);
                allowed
            }
        };
        if allowed {
            rows.push(json!({"session_id":id,"title":session["title"],"agent_id":agent,
                "last_active_at":session["last_active_at"].as_i64().or(session["created_at"].as_i64()),
                "relation":relation.unwrap_or("owned")}));
        }
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r["last_active_at"].as_i64().unwrap_or(0)));
    Ok((rows, owned))
}
/// `value` as text cut to `limit` characters, marking a cut.
fn clip(value: &Value, limit: usize) -> Value {
    let text = value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned);
    if text.chars().count() <= limit {
        return json!(text);
    }
    json!(format!(
        "{}… [cut]",
        text.chars().take(limit).collect::<String>()
    ))
}

/// Text of a message interaction item.
fn message_text(item: &Value) -> String {
    item["content"].as_str().map_or_else(
        || {
            item["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        },
        str::to_owned,
    )
}

/// Number interactions into turns: a user message, an agent reply, or a tool call with
/// its result.
fn turns(items: &[(i64, String, Value)], limit: usize) -> Vec<Value> {
    turn_steps(items, limit).0
}

/// [`turns`], and for each turn the sequence number of the last interaction that belongs to it:
/// a tool's result counts for the turn of its call.
fn turn_steps(items: &[(i64, String, Value)], limit: usize) -> (Vec<Value>, Vec<i64>) {
    let mut turns: Vec<Value> = Vec::new();
    let mut steps: Vec<i64> = Vec::new();
    let mut calls: HashMap<String, usize> = HashMap::new();
    for (seq, run, item) in items {
        match item["type"].as_str().unwrap_or("") {
            "message" => {
                let kind = if item["role"] == "user" {
                    "user"
                } else {
                    "agent"
                };
                turns.push(json!({"turn":turns.len()+1,"run_id":run,"kind":kind,
                    "text":clip(&json!(message_text(item)),limit)}));
            }
            "function_call" => {
                if let Some(id) = item["call_id"].as_str() {
                    calls.insert(id.to_owned(), turns.len());
                }
                turns.push(json!({"turn":turns.len()+1,"run_id":run,"kind":"tool",
                    "tool":item["name"],"arguments":clip(&item["arguments"],limit),"result":null}));
            }
            "function_call_output" => {
                if let Some(at) = item["call_id"].as_str().and_then(|id| calls.get(id)) {
                    turns[*at]["result"] = clip(&item["output"], limit);
                    steps[*at] = *seq;
                }
            }
            _ => {}
        }
        steps.resize(turns.len(), *seq);
    }
    (turns, steps)
}

/// Chat rows read per page (the chat store's maximum is 50), and at most per session, to
/// find the user's messages.
const CHAT_PAGE: i64 = 50;
// A larger page is refused by the store (`Invalid chat page bounds`) and fails every read.
const _: () = assert!(CHAT_PAGE >= 1 && CHAT_PAGE <= 50);
const MAX_CHAT_ROWS: usize = 5000;

/// Session `target`'s last `limit` interactions with the user's chat messages added: a run's
/// interactions record the model's output but not the message that started the run.
async fn session_items(
    host: &dyn NativeHost,
    target: &str,
    limit: i64,
) -> Result<Vec<(i64, String, Value)>> {
    let mut items = host.store().session_interactions(target, limit).await?;
    show_queued(
        &mut items,
        &host.store().queued_message_steps(target).await?,
    );
    Ok(with_user_messages(items, &chat_rows(host, target).await?))
}

/// Make user messages of the interactions `queued`, which hold what came through the queue. Their
/// chat rows name no run, so [`with_user_messages`] cannot place them.
fn show_queued(items: &mut [(i64, String, Value)], queued: &[i64]) {
    let queued: HashSet<i64> = queued.iter().copied().collect();
    for (_, _, item) in items.iter_mut().filter(|(seq, _, _)| queued.contains(seq)) {
        let text = message_text(item)
            .replace(JOINED_BEFORE, "")
            .replace(JOINED_AFTER, "");
        *item = json!({"type":"message","role":"user","content":text});
    }
}

/// The first [`MAX_CHAT_ROWS`] chat rows of session `target`, oldest first.
async fn chat_rows(host: &dyn NativeHost, target: &str) -> Result<Vec<Value>> {
    let mut rows = Vec::new();
    let mut after = 0;
    while rows.len() < MAX_CHAT_ROWS {
        let page = host
            .model_chat_page(host.store(), target, after, CHAT_PAGE, host.actor())
            .await?;
        let Some(messages) = page["messages"].as_array() else {
            break;
        };
        for row in messages {
            match row["seq"].as_i64() {
                Some(seq) if seq > after => after = seq,
                _ => return Err(anyhow!("Chat cursor order conflict")),
            }
            rows.push(row.clone());
        }
        if messages.is_empty() || page["has_more"] != true {
            break;
        }
    }
    Ok(rows)
}

/// Put each user chat message in `rows` before the first interaction of the run it started,
/// unless that run already records a user message before it.
fn with_user_messages(
    items: Vec<(i64, String, Value)>,
    rows: &[Value],
) -> Vec<(i64, String, Value)> {
    let mut asked: HashMap<&str, Vec<&Value>> = HashMap::new();
    for row in rows.iter().filter(|row| row["role"] == "user") {
        if let Some(run) = row["run_id"].as_str() {
            asked.entry(run).or_default().push(row);
        }
    }
    let mut out = Vec::with_capacity(items.len() + asked.len());
    for (seq, run, item) in items {
        // Only what opens the run stands for its chat message; later ones joined it.
        let rows = asked.remove(run.as_str()).unwrap_or_default();
        if !(item["type"] == "message" && item["role"] == "user") {
            for row in rows {
                out.push((
                    seq,
                    run.clone(),
                    json!({"type":"message","role":"user","content":row["content"]}),
                ));
            }
        }
        out.push((seq, run, item));
    }
    out
}

/// Run tool `name` with `args` at `call`'s position.
pub async fn execute(
    host: &dyn NativeHost,
    call: Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let Call {
        sid,
        run_id: rid,
        pending_id: pending,
        ..
    } = call;
    let run = host.authorize(call, name, args, &cancel).await?;
    owner_required(host)?;
    let q: Args = serde_json::from_value(args.clone())?;
    let request_id = digest(&json!([sid, rid, pending]));
    let output = match name {
        "list_sessions" => list_sessions::run(host, sid, &q).await?,
        "search_sessions" => search_sessions::run(host, sid, &q).await?,
        "list_delegatable_agents" => {
            list_delegatable_agents::run(host, sid, q.find.as_deref().unwrap_or("")).await?
        }
        "promote_spawn" => {
            promote_spawn::run(host, call, args, &cancel, &run, &request_id, q).await?
        }
        "run_optimizer" => run_optimizer::run(host, call, sid, name, args, &cancel, q).await?,
        "read_session" | "stop_session" => {
            let target = q
                .session_id
                .as_deref()
                .ok_or_else(|| anyhow!("Session ID required"))?;
            if let Some(refusal) = own_session_refusal(sid, target, name) {
                return Ok(refusal);
            }
            if name == "read_session" {
                read_session::run(host, sid, target, &q).await?
            } else {
                in_scope(host, sid, target).await?;
                let snapshot = host
                    .agent_request("GET", format!("/sessions/{target}?view=work"), json!({}))
                    .await?;
                stop_session::stop(host, target, &request_id, &snapshot).await?
            }
        }
        _ => return Err(anyhow!("Unknown Agent Management tool")),
    };
    Ok(json!({"status":"success","output":output}))
}

#[cfg(test)]
#[path = "../../tests/orchestration.rs"]
mod tests;
