//! What the agent receives for somebody who joined a chat, and which tools they have there
//! (docs/shared-conversations.md).
use super::shared_choices_tests::{call, change, join, person, sign_in};
use super::shared_modes_tests::{model, turn};
use super::*;
use crate::store::participation::ParticipationStoreExt;
use crate::store::shared_chat::{PersonChange, SharedSessionStoreExt};
use std::collections::BTreeSet;
use webagent_access::authority::{EARLIER_PART_TOOLS, OWNER_ONLY_TOOLS};
use webagent_access::Reason;
use webagent_chat_host_storage::{SharedChatStore, TaskListStore};

/// An app whose agent answers "Done." to everything, and the requests it got.
async fn answering() -> (
    TempDir,
    App,
    Arc<Mutex<Vec<Value>>>,
    tokio::task::JoinHandle<()>,
) {
    let (root, mut app) = fixture().await;
    let _ = settings(State(app.clone()), Json(json!({"model":"pinned-model"})))
        .await
        .unwrap();
    fixture_model(&app, "pinned-model").await;
    let (requests, server) = model(&mut app).await;
    (root, app, requests, server)
}

/// `user` comes into the owner's chat seeing it from now on only.
async fn join_from_now(app: &App, sid: &str, user: &str) {
    app.store
        .register_shared_session("admin", sid, "shared_default")
        .await
        .unwrap();
    let what = PersonChange::Joined {
        whole_history: false,
        guest: false,
    };
    change(app, sid, user, what).await;
    app.store.shared_join(sid, user).await.unwrap();
}

/// S7: the request made for somebody who sees the chat from joining holds their message, and no
/// earlier text, file or task, nor a tool that reads one of them.
#[tokio::test]
async fn a_from_joining_request_carries_no_earlier_text_file_or_task() {
    const EARLIER: [&str; 4] = [
        "PELICAN typed",
        "WALRUS in the file",
        "BADGER the task",
        "OTTER.txt",
    ];
    const THEIRS: &str = "HERON asks now";
    let (_root, app, requests, server) = answering().await;
    let sid = conversation(&app).await;
    let list = json!({"revision":1,"next_section":1,"sections":[{"id":"s1",
        "title":EARLIER[2],"origin":"user","status":"open","steps":[{"id":"s1.1","label":"Look",
        "status":"open"}],"next_step":1}]});
    app.store
        .task_list_user_write(&sid, "seed", 0, &list, &json!(["s1 added"]), &json!({}))
        .await
        .unwrap();
    let body = json!({"client_message_id":uuid(),"text":EARLIER[0],"attachments":[
        {"name":EARLIER[3],"media_type":"text/plain","text":EARLIER[1]}]});
    let (_, Json(sent)) = send(State(app.clone()), Path(sid.clone()), Json(body))
        .await
        .unwrap();
    turn(&app, sent["run_id"].as_str().unwrap()).await;

    share_chats(&app, true).await;
    let bob = person(&app, "context-bob", true).await;
    join_from_now(&app, &sid, &bob).await;
    let cookie = sign_in(&app, &bob).await;
    let (status, sent) = call(
        &app,
        &cookie,
        "POST",
        &format!("{sid}/messages"),
        json!({"client_message_id":uuid(),"text":THEIRS}),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{sent}");
    let id = sent["run_id"].as_str().unwrap();
    // The loop reads the part of the chat this person sees before it starts their run.
    let mut run = app.run(id).await.unwrap();
    assert_eq!(run["requester_user_id"], bob);
    run["input"] = json!(app.store.shared_model_context(&sid, &bob).await.unwrap());
    run["context_hydration_pending"] = json!(false);
    app.store.put(&key("run", id), &run).await.unwrap();
    running(&app, id, id).await;
    execute_run(app.clone(), id.into(), id.into(), CancellationToken::new())
        .await
        .unwrap();
    server.abort();

    let requests = requests.lock().await;
    let (theirs, owners): (Vec<&Value>, Vec<&Value>) = requests
        .iter()
        .partition(|request| request.to_string().contains(THEIRS));
    let owners = json!(owners).to_string();
    for text in [EARLIER[0], EARLIER[1], EARLIER[2]] {
        assert!(owners.contains(text), "the owner's request misses {text}");
    }
    let mut offered = BTreeSet::new();
    for request in theirs {
        for text in EARLIER {
            assert!(!request.to_string().contains(text), "{text}: {request}");
        }
        let tools = request["tools"].as_array().into_iter().flatten();
        offered.extend(tools.filter_map(|tool| tool["name"].as_str()));
    }
    assert!(offered.contains("load_skill"), "{offered:?}");
    for name in OWNER_ONLY_TOOLS.iter().chain(EARLIER_PART_TOOLS) {
        assert!(!offered.contains(name), "{name} is offered");
    }
    assert_eq!(app.run(id).await.unwrap()["status"], "completed");
}

/// The owner's saved files are Off for somebody who joined, whatever the agent's own setting
/// says, so a call never asks anybody; the owner keeps them.
#[tokio::test]
async fn user_files_are_not_offered_to_a_joined_person_and_never_ask() {
    let (_root, app) = fixture().await;
    grant_everywhere(&app, "user_files").await;
    let sid = conversation(&app).await;
    share_chats(&app, true).await;
    let bob = person(&app, "files-bob", true).await;
    join(&app, &sid, &bob).await;
    for saved in [access::Permission::Auto, access::Permission::Ask] {
        for name in OWNER_ONLY_TOOLS {
            if !name.contains("file") {
                continue;
            }
            set_tool_permission(&app, name, saved).await;
            let joined = crate::shared_chat::live_access(&app.store, &bob, &sid, "shared_default")
                .await
                .unwrap()
                .tool_decision_for_abilities(name, &["user_files".into()], true, true);
            assert_eq!(joined.permission, access::Permission::Off, "{name}");
            assert_eq!(joined.reason, Reason::NotInThisChat, "{name}");
            let owner =
                crate::shared_chat::live_access(&app.store, "admin", &sid, "shared_default")
                    .await
                    .unwrap()
                    .tool_decision_for_abilities(name, &["user_files".into()], true, true);
            assert_ne!(owner.reason, Reason::NotInThisChat, "{name}");
        }
    }
}

/// Folding the chat rewrites what the owner's runs continue from, so only the owner may ask.
#[tokio::test]
async fn only_the_owner_may_compact_a_shared_chat() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    share_chats(&app, true).await;
    let bob = person(&app, "compact-bob", true).await;
    join(&app, &sid, &bob).await;
    let url = format!("{sid}/compact");
    for (user, refused) in [(bob.as_str(), true), ("admin", false)] {
        let cookie = sign_in(&app, user).await;
        let body = json!({"client_message_id":uuid()});
        let (status, answer) = call(&app, &cookie, "POST", &url, body).await;
        assert_eq!(
            status == StatusCode::FORBIDDEN,
            refused,
            "{status} {answer}"
        );
    }
}

/// Ids made for one chat, run or call, replaced so that two chats can be compared.
fn without_ids(text: &str) -> String {
    let id = |c: char| c.is_ascii_hexdigit() || c == '-';
    let mut out = String::new();
    let mut word = String::new();
    // The space ends the last word.
    for c in text.chars().chain([' ']) {
        if id(c) {
            word.push(c);
            continue;
        }
        out.push_str(if word.len() >= 32 { "ID" } else { &word });
        word.clear();
        out.push(c);
    }
    out
}

/// A chat nobody joined sends the model the same request whether the agent shares its chats or
/// not.
#[tokio::test]
async fn an_unshared_chat_builds_the_same_request() {
    let (_root, app, requests, server) = answering().await;
    let mut built = Vec::new();
    for shared in [false, true] {
        share_chats(&app, shared).await;
        let sid = conversation(&app).await;
        let from = requests.lock().await.len();
        let id = queued(&app, &sid).await;
        turn(&app, &id).await;
        let request = requests.lock().await[from..]
            .iter()
            .find(|request| request["tools"].as_array().is_some_and(|t| !t.is_empty()))
            .cloned()
            .expect("a request with tools");
        // The local time of the call differs between the two.
        let input: Vec<&Value> = request["input"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| !item.to_string().contains("who started this run"))
            .collect();
        built.push([
            without_ids(&request["instructions"].to_string()),
            without_ids(&request["tools"].to_string()),
            without_ids(&json!(input).to_string()),
        ]);
    }
    server.abort();
    assert_eq!(built[0], built[1]);
}

/// Every tool is known here to be safe for somebody who joined a chat, or is taken from them.
/// Before a new tool goes in [`REVIEWED`], check that neither its call nor its answer reaches
/// this chat's folder, records, lists or earlier text, nor the owner's private files. One that
/// does belongs in `EARLIER_PART_TOOLS` or `OWNER_ONLY_TOOLS` (crates/modules/access).
#[test]
fn every_tool_is_reviewed_for_people_who_joined() {
    crate::tools::install_tool_defaults();
    let reviewed: BTreeSet<&str> = REVIEWED.split_whitespace().collect();
    let taken: BTreeSet<&str> = OWNER_ONLY_TOOLS
        .iter()
        .chain(EARLIER_PART_TOOLS)
        .copied()
        .collect();
    assert_eq!(reviewed.intersection(&taken).count(), 0);
    let definitions = webagent_abilities::tool_definitions::definitions();
    let unknown: Vec<&String> = definitions
        .keys()
        .filter(|name| !reviewed.contains(name.as_str()) && !taken.contains(name.as_str()))
        .collect();
    assert!(
        unknown.is_empty(),
        "review for people who joined: {unknown:?}"
    );
    // A renamed tool must not leave its old name behind. The Administrator pack may be absent.
    if cfg!(administrator_pack) {
        let gone: Vec<&&str> = taken
            .iter()
            .filter(|name| !definitions.contains_key(**name))
            .collect();
        assert!(gone.is_empty(), "no tools any more: {gone:?}");
    }
}

/// Tools that act for the person who asks (their own chats, account and connections), on the
/// agent itself or on an outside service, by ability.
const REVIEWED: &str = "
    broker_events broker_incidents steward_action
    prompt_slot_read prompt_slot_write
    test_login
    docs_audit_verdict
    repository_access
    prebuild_audit_dispute_result prebuild_audit_task_view prebuild_audit_verdict
    get_tunnel_url start_tunnel
    amazon_get_order amazon_list_inventory amazon_list_orders amazon_update_listing_price
    bigcommerce_create_checkout bigcommerce_get_product bigcommerce_list_orders
    bigcommerce_list_products
    btcpay_create_invoice btcpay_get_invoice btcpay_list_invoices
    ebay_create_inventory_item ebay_create_offer ebay_end_offer ebay_get_item
    ebay_list_my_active_listings ebay_search_items
    etsy_create_draft_listing etsy_list_my_shop_listings etsy_me etsy_search_listings
    paypal_capture_order paypal_create_order paypal_get_order
    shop_checkout shop_order shop_products shop_refund_request
    square_create_payment_link square_get_inventory square_list_catalog square_search_orders
    stripe_create_checkout stripe_get_checkout_session stripe_list_products
    create_agent delegate_to_agent edit_agent_prompt get_agent list_agent_templates
    list_agent_tools list_delegatable_agents list_my_agents list_sessions
    manage_agent_chat_config manage_agent_skills manage_session manage_widget_triggers
    message_session promote_spawn read_session run_optimizer search_sessions
    set_agent_ability set_agent_tool start_session start_spawn stop_session update_agent
    watch_sessions
    set_app_view
    cancel_automation event_subscribe event_unsubscribe list_automations
    list_delivery_channels list_event_sources list_event_subscriptions pause_automation
    remember_automation_state remind_me resume_automation run_automation_now schedule_task
    update_automation
    ask_user_form list_skills load_skill read_attachment search_this_session
    set_execution_mode
    change_agent_setting change_app_setting change_user_setting find_setting
    check_credential list_vault_keys request_credential
    decide_with_jev
    designer_add_picture designer_propose designer_read_element
    request_human staff_message_list staff_message_send staff_message_update
    generate_image
    issue_manage issue_read issue_write
    main_notes_read main_notes_write
    mcp_add_connection mcp_call_tool mcp_inspect_server mcp_list_connections mcp_list_tools
    mcp_search_servers
    add_peer list_peers remove_peer sync_now
    offer_choices
    edit_own_prompt read_own_prompt remove_own_skill save_own_skill
    calculate get_date get_time
    delete_webhook get_webhook_log list_webhooks register_webhook
    cf_account cf_cache_purge cf_cache_purge_all cf_d1_read cf_d1_write cf_dns_write
    cf_embed_snippet cf_kv_read cf_kv_write cf_pages_delete cf_pages_deploy cf_pages_read
    cf_pages_write cf_queue_write cf_queues_read cf_r2_read cf_r2_write cf_storage_delete
    cf_workers_delete cf_workers_pull cf_workers_read cf_workers_release cf_workers_write
    cf_zone_read
    gh_access gh_access_write gh_branch_delete gh_checks_read gh_commit gh_issues_read
    gh_issues_write gh_pr_create gh_pr_merge gh_pr_read gh_pr_write gh_pull gh_releases_read
    gh_releases_write gh_repo_create gh_repos_read
    gl_access gl_access_write gl_branch_delete gl_commit gl_issues_read gl_issues_write
    gl_mr_create gl_mr_merge gl_mr_read gl_mr_write gl_pipeline_read gl_pipeline_write
    gl_pull gl_releases_read gl_releases_write gl_repo_create gl_repos_read
    list_my_devices run_on_device
    document_get document_list_sources document_search
    knowledge_file_delete knowledge_file_get knowledge_file_list knowledge_file_save
    knowledge_file_search
    memory
    sql_describe sql_list_connections sql_query sql_search
    wiki_backlinks wiki_create wiki_delete wiki_get wiki_get_revision wiki_history wiki_list
    wiki_restore wiki_search wiki_set_status wiki_update
    workspace_get workspace_list_sources workspace_search
    request_site save_site
    ssh_cancel_job ssh_delete_connection ssh_list_connections ssh_list_jobs ssh_poll_job
    ssh_request_connection ssh_run_command ssh_start_job ssh_test_connection
    get_weather maps_geocode
    web_scrape_search web_scrape_url
    web_read web_search
    widget_settings_write widget_status widget_verify
";

/// The answer of `user_messages_read` in the administrator's chat `sid`, asked for by `person`;
/// a refusal before the tool starts counts as denied.
async fn users_wrote(app: &App, sid: &str, person: &str) -> Value {
    use crate::personal_reach_moved_tests::approved_call;
    const TOOL: &str = "user_messages_read";
    let mut view = app.clone();
    view.chat_actor = Some(person.to_owned());
    let args = json!({"action":"list"});
    let agent = "shared_default";
    let (run, pending) = approved_call(&view, sid, agent, "user_messages", TOOL, &args).await;
    let place = crate::tools::native::Call {
        sid,
        run_id: &run,
        generation: "fixture",
        pending_id: &pending,
    };
    let host = crate::tools::native_host::Host(&view);
    let stop = tokio_util::sync::CancellationToken::new();
    crate::tools::native::user_messages::execute(&host, place, TOOL, &args, stop)
        .await
        .unwrap_or_else(|error| json!({"status":"denied","output":error.to_string()}))
}

/// What app users wrote to the administrators shows only in a chat the administrator is alone in.
#[tokio::test]
async fn what_users_wrote_is_read_only_where_the_administrator_is_alone() {
    const SECRET: &str = "Private subject";
    use webagent_app_messages::store::{open, Opening, Post, Side};
    let (_root, app) = fixture().await;
    crate::personal_reach_moved_tests::allow(
        &app,
        "shared_default",
        "user_messages",
        &["user_messages_read"],
    )
    .await;
    share_chats(&app, true).await;
    let bob = person(&app, "messages-bob", true).await;
    let opening = Opening {
        user: &bob,
        source_type: "contact",
        source_id: "",
        subject: SECRET,
    };
    let first = Post {
        side: Side::User,
        author: Some(&bob),
        text: "Private text",
        answer_needed: false,
        reference: "r1",
    };
    let limits = webagent_app_messages::Settings::default();
    let stored = open(&app.store, &opening, &first, &limits, 1_800_000_000).await;
    assert!(stored.unwrap().is_ok());

    let sid = conversation(&app).await;
    let alone = users_wrote(&app, &sid, "admin").await;
    assert_eq!(alone["status"], "success", "{alone}");
    assert!(alone.to_string().contains(SECRET), "{alone}");

    join(&app, &sid, &bob).await;
    let shared = users_wrote(&app, &sid, "admin").await;
    assert_eq!(
        (&shared["status"], &shared["no_effect"]),
        (&json!("denied"), &json!(true)),
        "{shared}"
    );
    // Somebody who joined, no administrator, gets nothing either.
    let joined = users_wrote(&app, &sid, &bob).await;
    assert_eq!(joined["status"], "denied", "{joined}");
    for answer in [shared, joined] {
        assert!(!answer.to_string().contains(SECRET), "{answer}");
    }
}
