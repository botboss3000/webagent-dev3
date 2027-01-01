//! Agent Management runs as an ability plugin (`abilities/Core/agent_management`)
//! through `crate::extension_plugins`. This file keeps its tool list for schemas and the
//! startup check, and the route bridge its host requests (and Orchestration) go through.
use crate::tools::native::{agents_called, orchestration};
use crate::{api, shared_chat, App, CancellationToken};
use anyhow::{anyhow, Result};
use axum::{body::Body, Extension};
use serde_json::{json, Value};
use tower::ServiceExt;

/// Tool folders of the ability the plugin serves; their schemas live in
/// `tools/<tool>/<tool>.tool.json`. The session and sub agent tools in the same folder are served
/// by Chat and Orchestration and listed in `orchestration::TOOLS`.
pub const TOOLS: &[&str] = webagent_native_catalog::tool_lists::AGENT_MANAGEMENT;

/// Whether the plugin serves `name`.
pub fn owns(name: &str) -> bool {
    TOOLS.contains(&name)
}

pub fn schemas() -> Vec<Value> {
    crate::tools::folder_schemas(TOOLS)
}

/// Only fixed route callers use this bridge; no URL, method, identity or credential comes from model arguments.
pub async fn request(app: &App, method: &str, path: String, body: Value) -> Result<Value> {
    let actor = shared_chat::actor(app).to_owned();
    let mut caller = app.clone();
    caller.store = app.store.for_user(&actor).await?;
    caller.chat_access = None;
    caller.chat_actor = Some(actor.clone());
    let router = api::core_tools_router()
        // `_via` is set only here, never from a request: slot saves through this router are agent tool edits.
        .layer(Extension(json!({"_user_id":actor,"_via":"agent_tool"})))
        .layer(Extension(caller.clone()))
        .with_state(caller);
    let request = axum::http::Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json")
        .body(Body::from(serde_json::to_vec(&body)?))?;
    let response = router.oneshot(request).await?;
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), 2 * 1024 * 1024).await?;
    let result: Value = serde_json::from_slice(&bytes)
        .map_err(|_| anyhow!("Management API returned an invalid response"))?;
    if !status.is_success() {
        return Err(anyhow!(
            "{}",
            result["error"]
                .as_str()
                .unwrap_or("Management request rejected")
        ));
    }
    Ok(result)
}
/// The id of the agent `wanted` names, by id, short name or exact display name, among those the person
/// can use. With `sid`, only within the reach of that session's agent. An id is given back as it
/// is: what follows checks the access to it.
pub async fn agent_named(app: &App, sid: Option<&str>, wanted: &str) -> Result<String> {
    if app.store.agent_ids().await?.iter().any(|id| id == wanted) {
        return Ok(wanted.to_owned());
    }
    let mut list = request(app, "GET", "/models/agents".into(), json!({})).await?;
    if let Some(sid) = sid {
        list = agents_in_reach(app, sid, list).await?;
    }
    let agents = list["agents"].as_array().map_or(&[][..], Vec::as_slice);
    agents_called::pick(agents, wanted).map_err(|refused| anyhow!("invalid_arguments: {refused}"))
}

/// The agents of an agent list whose owners are within the reach of session `sid`'s agent.
pub async fn agents_in_reach(app: &App, sid: &str, mut list: Value) -> Result<Value> {
    let host = crate::tools::native_host::Host(app);
    // Why an agent was stopped is for people on its page, never for another agent.
    if let Some(answer) = list.as_object_mut() {
        answer.remove("stopped");
    }
    let reach = orchestration::reach(&host, sid).await?;
    if reach.all() {
        return Ok(list);
    }
    let mut kept = Vec::new();
    for agent in list["agents"].as_array().cloned().unwrap_or_default() {
        let id = agent["id"].as_str().unwrap_or("");
        if crate::tools::native::agent_owner_in_reach(&host, &reach, id).await? {
            kept.push(agent);
        }
    }
    list["agents"] = Value::Array(kept);
    Ok(list)
}

#[allow(clippy::too_many_arguments)]
pub async fn execute(
    app: &App,
    sid: &str,
    rid: &str,
    generation: &str,
    pending: &str,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    crate::extension_plugins::execute(crate::extension_plugins::Call {
        app,
        sid,
        run_id: rid,
        generation,
        pending,
        name,
        args,
        cancel,
        ability: "Core/agent_management",
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key;
    #[tokio::test]
    async fn owning_api_bridge_preserves_session_lifecycle_and_tenant_checks() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let snapshot = request(&app, "GET", format!("/sessions/{sid}"), json!({}))
            .await
            .unwrap();
        assert_eq!(snapshot["session"]["id"], sid);
        let mut foreign = app.clone();
        foreign.chat_actor = Some("absent-user".into());
        assert!(
            request(&foreign, "GET", format!("/sessions/{sid}"), json!({}))
                .await
                .is_err()
        );
        let body = json!({"client_request_id":"core-management-archive","expected_revision":snapshot["session"]["metadata"]["revision"].as_u64().or_else(||snapshot["session"]["metadata_revision"].as_u64()).unwrap_or(0)});
        let archived = request(&app, "POST", format!("/sessions/{sid}/archive"), body)
            .await
            .unwrap();
        assert!(archived.is_object());
        assert_eq!(
            app.store.get(&key("session", &sid)).await.unwrap().unwrap()["status"],
            "archived"
        );
    }
    /// A chat larger than the route bridge reads can still be stopped and watched: both read
    /// only what they need.
    #[tokio::test]
    async fn a_chat_over_the_bridge_limit_still_reports_its_open_work() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let mut run = json!({"id":crate::uuid(),"session_id":sid,"agent_id":"shared_default",
            "status":"running"});
        app.save_override(&mut run).await.unwrap();
        for n in 0..3 {
            let text = app
                .store
                .encode_user_record(&json!("x".repeat(1024 * 1024)));
            sqlx::query("INSERT INTO chat(id,session_id,run_id,role,content,created_at) VALUES(?,?,?,'assistant',?,1)")
                .bind(format!("large-{n}"))
                .bind(&sid)
                .bind(run["id"].as_str().unwrap())
                .bind(text.unwrap())
                .execute(&app.store.pool)
                .await
                .unwrap();
        }
        let read = |view: &str| request(&app, "GET", format!("/sessions/{sid}{view}"), json!({}));
        assert!(read("").await.is_err());
        let work = read("?view=work").await.unwrap();
        assert_eq!(work["runs"], json!([{"id":run["id"],"status":"running"}]));
        assert_eq!(work["queue"], json!([]));
        // Messages still waiting are listed; delivered ones are not.
        let entry = |id: &str, status: &str, revision: u64| {
            json!({"id":id,"status":status,"revision":revision,"choice":"steer",
                "content":"Next","context_content":"Next","attachments":[]})
        };
        let queue = json!({"schema_version":1,"session_id":sid,"revision":1,"held":false,
            "entries":[entry("waiting", "pending", 3), entry("sent", "delivered", 1)]});
        app.store
            .put(&format!("followup_queue:{sid}"), &queue)
            .await
            .unwrap();
        assert_eq!(
            read("?view=work").await.unwrap()["queue"],
            json!([{"id":"waiting","status":"pending","revision":3}])
        );
        assert_eq!(
            read("?view=summary").await.unwrap()["session"]["id"],
            json!(sid)
        );
    }
    /// Lets the default agent run Agent Management's session tools without approval.
    async fn allow_session_tools(app: &App) {
        use crate::store::StoreRootExt;
        use webagent_access_host_storage::{AccessPolicyStore, CapabilityStore};
        let mut level = app
            .store
            .live_access("admin", "shared_default")
            .await
            .unwrap()
            .capability_level;
        level.ability_exposure.insert(
            "agent_management".into(),
            webagent_access::capabilities::Exposure::Loaded,
        );
        let revision = app
            .store
            .capability_levels("shared_default")
            .await
            .unwrap()
            .revision;
        app.store
            .save_capability_level("shared_default", level, revision)
            .await
            .unwrap();
        let grants = app
            .store
            .agent_ability_permissions("shared_default")
            .await
            .unwrap();
        let mut permissions: std::collections::BTreeMap<String, crate::access::Permission> =
            serde_json::from_value(grants["ability_permissions"].clone()).unwrap();
        permissions.insert("agent_management".into(), crate::access::Permission::Auto);
        app.store
            .set_agent_ability_permissions(
                "shared_default",
                grants["revision"].as_u64().unwrap(),
                permissions,
            )
            .await
            .unwrap();
        for tool in ["list_sessions", "read_session"] {
            crate::runtime_tests::set_tool_permission(app, tool, crate::access::Permission::Auto)
                .await;
        }
    }

    /// Runs Agent Management tool `name` from session `sid` as an approved pending call.
    async fn call_tool(app: &App, sid: &str, name: &str, args: Value) -> Value {
        app.store
            .put(
                &format!("session_ability_state:{sid}"),
                &json!({"revision":1,"active":["base","agent_management"],"suppressed":[]}),
            )
            .await
            .unwrap();
        let rid = crate::uuid();
        let pending = crate::uuid();
        let mut run = json!({"id":rid,"session_id":sid,"agent_id":"shared_default","status":"running",
            "generation":"fixture","loaded_abilities":["agent_management"],
            "pending":{"id":pending,"name":name,"state":"executing","arguments":args,"human_approved":true}});
        app.save_override(&mut run).await.unwrap();
        crate::tools::native::orchestration::execute(
            &crate::tools::native_host::Host(app),
            crate::tools::native::Call {
                sid,
                run_id: &rid,
                generation: "fixture",
                pending_id: &pending,
            },
            name,
            &args,
            CancellationToken::new(),
        )
        .await
        .unwrap()
    }

    /// Session tools read each listed session's own runs: 205 stopped runs saved ahead of a
    /// child's live run (which filled the old 200-run window) no longer hide it, and a chat
    /// stored for another owner is still never listed.
    #[tokio::test]
    async fn session_tools_find_a_live_run_past_two_hundred_older_runs() {
        use crate::store::StoreRootExt as _;
        use webagent_accounts_host::AccountsStore as _;
        let (_root, app) = crate::runtime_tests::fixture().await;
        allow_session_tools(&app).await;
        let parent = crate::runtime_tests::conversation(&app).await;
        let mut others = Vec::new();
        for _ in 0..5 {
            others.push(crate::runtime_tests::conversation(&app).await);
        }
        for i in 0..205 {
            let mut run = json!({"id":format!("stale{i}"),"session_id":others[i % 5],
                "agent_id":"shared_default","status":"stopped","error":"Stopped by the user"});
            app.save_override(&mut run).await.unwrap();
        }
        // Ten live sub agents: the default concurrent limit.
        let mut children = Vec::new();
        for i in 0..10 {
            let child = crate::runtime_tests::conversation(&app).await;
            let mut session = app
                .store
                .get(&key("session", &child))
                .await
                .unwrap()
                .unwrap();
            session["parent_session_id"] = json!(parent);
            app.store
                .put(&key("session", &child), &session)
                .await
                .unwrap();
            let mut run = json!({"id":format!("live{i}"),"session_id":child,
                "agent_id":"shared_default","status":"running"});
            app.save_override(&mut run).await.unwrap();
            children.push(child);
        }
        let mut account = app.store.account_by_id("admin").await.unwrap().unwrap();
        account["user_id"] = json!("other");
        account["username"] = json!("other");
        sqlx::query("INSERT INTO user_accounts(user_id,username,value) VALUES('other','other',?)")
            .bind(app.store.seal_account(&account).unwrap())
            .execute(&app.store.accounts_pool)
            .await
            .unwrap();
        let foreign_store = app.store.for_user("other").await.unwrap();
        let foreign = crate::uuid();
        foreign_store
            .put(
                &key("session", &foreign),
                &json!({"id":foreign,"status":"active","agent_id":"shared_default",
                    "parent_session_id":parent,"title":"Not yours"}),
            )
            .await
            .unwrap();

        let listed = call_tool(&app, &parent, "list_sessions", json!({"limit":50})).await;
        let rows = listed["output"]["sessions"].as_array().unwrap().clone();
        for child in &children {
            let row = rows.iter().find(|r| r["session_id"] == *child).unwrap();
            assert_eq!(row["run_status"], "running", "{row}");
        }
        assert!(rows.iter().all(|r| r["session_id"] != foreign));
        assert!(rows.iter().all(|r| r["title"] != "Not yours"));

        let read = call_tool(
            &app,
            &parent,
            "read_session",
            json!({"session_id":children[0]}),
        )
        .await;
        assert_eq!(read["output"]["run_status"], "running", "{read}");

        // start_spawn counts all ten as live and refuses an eleventh.
        let refused = crate::tools::native::orchestration::spawn_limits(
            &crate::tools::native_host::Host(&app),
            &parent,
            "start_spawn",
        )
        .await
        .unwrap_err();
        assert!(
            refused.to_string().contains("Concurrent sub agent limit"),
            "{refused}"
        );
    }
}
