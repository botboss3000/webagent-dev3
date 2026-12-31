//! The administrator's routes: who may use them, what leaves the app, and lost answers. Every
//! message and refusal of the contract goes through them in `examples_tests`.
use super::pretend::Conn;
use super::*;
use crate::api::route_guard_table::GUARDED;
use crate::plus_tier_moved_tests::{call, owned_agent, sign_in_as};
use axum::body::Body;
use axum::http::Request;
use tower::ServiceExt;
use webagent_access::identity::{AGENT_BROWSER, HANDOVER_PAGE, OUTSIDE_AGENT, TEST_PERSONA};

const ADMIN: &str = "/api/v3/admin/billing";
const RATES: &str = "/api/v3/billing/rates";

impl World {
    /// Calls the route `path` below `/admin/billing` as an administrator, in a task.
    async fn admin(
        &self,
        method: &'static str,
        path: &str,
        body: Value,
    ) -> tokio::task::JoinHandle<(StatusCode, Value)> {
        let token = sign_in_as(&self.app, "admin").await;
        let (app, path) = (self.app.clone(), format!("{ADMIN}{path}"));
        tokio::spawn(async move { call(&app, method, &path, &token, body).await })
    }

    /// What the owner reads as prices. `asks`: billing is asked for them.
    async fn rates(&self, conn: &mut Conn, asks: bool) {
        let token = sign_in_as(&self.app, &self.owner).await;
        let app = self.app.clone();
        let asked =
            tokio::spawn(async move { call(&app, "GET", RATES, &token, Value::Null).await });
        if asks {
            let line = conn.expect("get_rates").await;
            let rates = json!({"ok":true,"prices_revision":4,"rates":[],"more":false});
            conn.reply(&line, rates).await;
        }
        assert_eq!(soon("prices", asked).await.unwrap().0, StatusCode::OK);
        conn.quiet(Duration::from_millis(20)).await;
    }
}

fn save() -> Value {
    json!({"revision":4,"markup_bp":3000,"entries":[],"confirm_large_change":false})
}

/// The nine routes with something in place of each account and payment.
fn routes() -> Vec<(&'static str, String)> {
    let routes: Vec<_> = GUARDED
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(_, path)| path.starts_with(ADMIN))
        .map(|(method, path)| {
            (
                method,
                path.replace("{user}", "admin").replace("{held_id}", "h_1"),
            )
        })
        .collect();
    assert_eq!(routes.len(), 9);
    routes
}

/// Each handler refuses by itself, whatever stands in front of it. Widgets and the page behind an
/// outside agent's link are also refused by the route table, for every route it does not list
/// (`embed.rs`, `handover_tests.rs`).
#[tokio::test]
async fn nobody_else_reaches_the_administrators_routes() {
    let (mut world, _billing, mut conn) = World::connected("charging").await;
    let operator = member(&world.app, "operator", "plus").await;
    let agent = owned_agent(&world.app, &operator).await;
    let live = world.app.store.live_access(&operator, &agent).await;
    assert_eq!(live.unwrap().capability_level.id, "operator");
    world.app.store.set_registration_policy("open").unwrap();
    let guest = world.app.store.create_guest_account().await.unwrap();
    let guest = guest["user_id"].as_str().unwrap().to_owned();
    let mut callers = vec![
        json!({"_user_id":world.owner}),
        json!({"_user_id":operator}),
        json!({"_user_id":guest,"_role":"guest"}),
        json!({"_user_id":world.owner,"_credential":TEST_PERSONA}),
        json!({"_user_id":"admin","_embed_agent":"shared_default"}),
        json!({"_user_id":"admin","_credential":"widget"}),
    ];
    for credential in [AGENT_BROWSER, OUTSIDE_AGENT, HANDOVER_PAGE] {
        callers.push(json!({"_user_id":"admin","_credential":credential}));
    }
    let request = |method: &str, path: &str| {
        Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap()
    };
    for identity in callers {
        let router = webagent_app_access::billing::admin_router()
            .layer(Extension(identity.clone()))
            .layer(Extension(world.app.clone()))
            .with_state(world.app.clone());
        for (method, path) in routes() {
            // The right counts before anything that is wrong with the request.
            let mut path = path.replace("/api/v3", "");
            if (method, path.as_str()) == ("GET", "/admin/billing/gift-allowances") {
                path.push_str("?users=admin");
            }
            let answer = router.clone().oneshot(request(method, &path)).await;
            assert_eq!(
                answer.unwrap().status(),
                StatusCode::FORBIDDEN,
                "{identity}: {method} {path}"
            );
        }
    }
    // The same in front of the handlers, for real sign-ins.
    for user in [&world.owner, &operator, &guest] {
        let token = sign_in_as(&world.app, user).await;
        for (method, path) in routes() {
            let (status, _) = call(&world.app, method, &path, &token, json!({})).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{user}: {method} {path}");
        }
    }
    // Billing heard of the new accounts' tiers, and of none of the requests.
    while let Ok(sent) = tokio::time::timeout(Duration::from_millis(50), conn.next()).await {
        let sent = sent.expect("the connection stays open");
        let kind = sent["type"].as_str().unwrap();
        assert!(matches!(kind, "owner_tier" | "usage_ready"), "{kind}");
        conn.reply(&sent, json!({"ok":true})).await;
    }
    world.stop().await;
}

/// The app names who asks and what is for sale; a page cannot, and nothing of it is sent.
#[tokio::test]
async fn a_page_cannot_name_somebody_else_or_an_unknown_account() {
    let (mut world, _billing, mut conn) = World::connected("waiting").await;
    let with = |mut body: Value, name: &str, value: Value| {
        body[name] = value;
        body
    };
    let assign = json!({"reason":"why","decision":"assign","user":"u_nobody"});
    let owner = json!(world.owner);
    for (method, path, body, field) in [
        ("PUT", "/prices", with(save(), "by", owner.clone()), "by"),
        (
            "POST",
            "/start",
            json!({"prices_revision":4,"open_models":[]}),
            "open_models",
        ),
        (
            "PUT",
            "/gift-allowances/admin",
            json!({"monthly_cents":5,"user":owner}),
            "user",
        ),
        ("POST", "/held-payments/h_1", assign.clone(), "user"),
        (
            "POST",
            "/held-payments/h_1",
            with(assign, "user", json!("No Id")),
            "user",
        ),
        (
            "POST",
            "/adjustments",
            json!({"reason":"why","user":"u_nobody","what":"credit","amount_cents":5,
                "reference":"adj-1"}),
            "user",
        ),
        ("POST", "/adjustments", json!({"reason":"why"}), "user"),
        (
            "PUT",
            "/gift-allowances/u_nobody",
            json!({"monthly_cents":5}),
            "user",
        ),
        (
            "POST",
            "/purchase-block/u_nobody/clear",
            json!({"reason":"why"}),
            "user",
        ),
        ("POST", "/purchase-block/admin/clear", json!([]), ""),
        ("GET", "/gift-allowances?users=", Value::Null, "users"),
        ("GET", "/gift-allowances?users=a,No", Value::Null, "users"),
    ] {
        let (status, page) = world.admin(method, path, body).await.await.unwrap();
        assert_eq!(
            (status, &page["error"], &page["field"]),
            (
                StatusCode::BAD_REQUEST,
                &json!("bad_request"),
                &json!(field)
            ),
            "{method} {path}"
        );
    }
    let many = format!("/gift-allowances?users={}", vec!["a"; 201].join(","));
    let (status, _) = world.admin("GET", &many, Value::Null).await.await.unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    conn.quiet(Duration::from_millis(50)).await;
    world.stop().await;
}

/// The server says which models must have a price. A closed page does not stop the start: without
/// an answer the app still greets again and hears that billing charges now.
#[tokio::test]
async fn the_start_names_the_published_models_and_outlives_its_page() {
    let (mut world, billing, mut conn) = World::connected("waiting").await;
    let model = |id: &str, transport| (id.to_owned(), format!("{id}-model"), transport);
    let many: Vec<_> = (0..201)
        .map(|n| model(&format!("m{n}"), Transport::ANTHROPIC_API))
        .collect();
    world.publish(&many).await;
    let start = json!({"prices_revision":4});
    let refused = world.admin("POST", "/start", start.clone()).await;
    let (status, page) = refused.await.unwrap();
    assert_eq!(
        (status, &page["field"]),
        (StatusCode::BAD_REQUEST, &json!("open_models"))
    );
    conn.quiet(Duration::from_millis(50)).await;

    // Neither does one that owners can't be charged for.
    world.publish(&[model("odd", Transport::DEEPSEEK)]).await;
    let refused = world.admin("POST", "/start", start.clone()).await;
    let (status, page) = refused.await.unwrap();
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let text = page["message"].as_str().unwrap();
    assert!(
        text.contains("Administrators only") && text.contains("odd ("),
        "{text}"
    );
    conn.quiet(Duration::from_millis(50)).await;

    world
        .publish(&[
            model("cloud", Transport::ANTHROPIC_API),
            model("own", Transport::Local),
            model("bridge", Transport::ClaudeBridge),
        ])
        .await;
    let page = world.admin("POST", "/start", start).await;
    let line = conn.expect("start_charging").await;
    page.abort();
    assert_eq!(
        (&line["by"], &line["prices_revision"], &line["open_models"]),
        (
            &json!("admin"),
            &json!(4),
            &json!([{"entry_id":"cloud","model":"cloud-model"}])
        )
    );
    conn.closed().await;
    let mut conn = world.connect(&billing, "charging").await;
    world
        .until("SELECT state='charging' FROM billing_link", 1)
        .await;
    conn.quiet(Duration::from_millis(50)).await;
    world.stop().await;
}

/// Saved prices show at once, also when nobody knows whether they were saved, and nothing whose
/// answer is lost is sent again.
#[tokio::test]
async fn saved_prices_show_at_once_and_a_lost_answer_is_sent_once() {
    let mut world = World::still().await;
    world.change(|settings| settings.request_timeout_seconds = 1);
    let billing = Pretend::bind(&world.socket());
    world.start();
    let mut conn = world.connect(&billing, "charging").await;
    world.rates(&mut conn, true).await;
    world.rates(&mut conn, false).await;

    let saved = world.admin("PUT", "/prices", save()).await;
    let line = conn.expect("set_prices").await;
    conn.reply(
        &line,
        json!({"ok":true,"result":"applied","revision":5,"saved_at":NOW}),
    )
    .await;
    assert_eq!(saved.await.unwrap().0, StatusCode::OK);
    world.rates(&mut conn, true).await;
    world.rates(&mut conn, false).await;

    let lost = world.admin("PUT", "/prices", save()).await;
    let line = conn.expect("set_prices").await;
    let (status, page) = lost.await.unwrap();
    assert_eq!(
        (status, &page["error"]),
        (StatusCode::GATEWAY_TIMEOUT, &json!("result_unknown"))
    );
    world.rates(&mut conn, true).await;
    // Billing saves them only now: what it said about prices meanwhile is outdated again.
    conn.reply(
        &line,
        json!({"ok":true,"result":"applied","revision":6,"saved_at":NOW}),
    )
    .await;
    conn.request("offers", json!({})).await;
    world.rates(&mut conn, true).await;

    let correction = json!({"reason":"why","user":world.owner,"what":"credit","amount_cents":5,
        "reference":"adj-1"});
    let lost = world.admin("POST", "/adjustments", correction).await;
    conn.expect("adjust_owner").await;
    let (status, page) = lost.await.unwrap();
    assert_eq!(
        (status, &page["error"]),
        (StatusCode::GATEWAY_TIMEOUT, &json!("result_unknown"))
    );
    conn.quiet(Duration::from_millis(200)).await;
    world.stop().await;
}

/// The price list is of one revision, however many pages it has.
#[tokio::test]
async fn the_price_list_is_read_again_when_somebody_saves_in_between() {
    let (mut world, _billing, mut conn) = World::connected("charging").await;
    let asked = world.admin("GET", "/prices", Value::Null).await;
    let price = |id: &str, input: i64| json!({"entry_id":id,"model":"m","input":input});
    for (after, revision, entry, more) in [
        (Value::Null, 4, price("a", 1), true),
        (json!({"entry_id":"a","model":"m"}), 5, price("b", 2), false),
        (Value::Null, 5, price("a", 3), true),
        (json!({"entry_id":"a","model":"m"}), 5, price("b", 2), false),
    ] {
        let line = conn.expect("get_prices").await;
        assert_eq!(line["after"], after);
        let page = json!({"ok":true,"revision":revision,"markup_bp":3000,"saved_at":NOW,
            "entries":[entry],"more":more});
        conn.reply(&line, page).await;
    }
    assert_eq!(
        asked.await.unwrap(),
        (
            StatusCode::OK,
            json!({"revision":5,"markup_bp":3000,"saved_at":NOW,
                "entries":[price("a", 3), price("b", 2)]})
        )
    );
    world.stop().await;
}

/// The app's own view needs no billing; everything else says that there is no connection.
#[tokio::test]
async fn the_overview_answers_without_billing() {
    let mut world = World::still().await;
    let (status, page) = world.admin("GET", "", Value::Null).await.await.unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        page,
        json!({"configured":false,"connected":false,"situation":"never_connected","state":null,
            "charging_since":null,"bridges_closed":false,"prices_revision":0,"lost_at":null,"clock_start":null,
            "paused":false,"unread_calls":null,"waiting_changes":0,"service":null,
            "service_error":null})
    );

    let billing = Pretend::bind(&world.socket());
    world.start();
    let conn = world.connect(&billing, "charging").await;
    drop((conn, billing));
    world
        .until("SELECT lost_at IS NOT NULL FROM billing_link", 1)
        .await;
    world.calls(1, 3, &world.owner, NOW).await;
    world.choose(&world.owner, "plus").await;
    world.hub.set_clock(Some(NOW + 3_600));
    let (_, page) = world.admin("GET", "", Value::Null).await.await.unwrap();
    assert_eq!(
        page,
        json!({"configured":true,"connected":false,"situation":"on","state":"charging",
            "charging_since":NOW-86_400,"bridges_closed":true,"prices_revision":4,"lost_at":NOW,"clock_start":NOW,
            "paused":true,"unread_calls":3,"waiting_changes":1,"service":null,
            "service_error":null})
    );
    let reason = json!({"reason":"why"});
    let clear = format!("/purchase-block/{}/clear", world.owner);
    for (method, path, body) in [
        ("GET", "/prices", Value::Null),
        ("PUT", "/prices", save()),
        ("POST", "/start", json!({"prices_revision":4})),
        ("GET", "/gift-allowances?users=admin", Value::Null),
        ("POST", clear.as_str(), reason),
    ] {
        let (status, page) = world.admin(method, path, body).await.await.unwrap();
        assert_eq!(
            (status, &page["error"]),
            (StatusCode::SERVICE_UNAVAILABLE, &json!("unavailable")),
            "{method} {path}"
        );
    }
    world.stop().await;
}

/// Publishing asks for a price only once billing charges, and only for what opens to owners:
/// a new model, one on another provider model, one that was for administrators only, and an
/// earlier publication that has one. Everything else also works while billing is away.
#[tokio::test]
async fn a_model_is_published_to_owners_only_with_a_price() {
    use Transport::{ClaudeBridge, Local};
    let (mut world, billing, mut conn) = World::connected("waiting").await;
    let model = |id: &str, transport| (id.to_owned(), format!("{id}-model"), transport);
    let store = world.app.store.clone();
    // Saves these entries as the draft; `closed` are for administrators only. Gives the revision.
    let draft = async |models: &[(String, String, Transport)], closed: &[&str]| {
        let mut entries = World::entries(models);
        for id in closed {
            entries.get_mut(*id).unwrap().administrators_only = true;
        }
        let known = store.models_repository().platform_roster().await.unwrap();
        let known = known.map_or(0, |roster| roster.revision);
        let roster = store.mutate_platform_roster(known, Mutation::Draft { entries }, "admin");
        roster.await.unwrap().revision
    };
    let token = sign_in_as(&world.app, "admin").await;
    let app = world.app.clone();
    let publish = |route: &'static str, body: Value| {
        let (app, token) = (app.clone(), token.clone());
        let path = format!("/api/v3/admin/models/catalog/{route}");
        tokio::spawn(async move { call(&app, "POST", &path, &token, body).await })
    };
    let now = |revision: u64| json!({"expected_revision":revision});
    let a = model("a", Transport::ANTHROPIC_API);
    let renamed = (
        "a".to_owned(),
        "other-model".to_owned(),
        Transport::ANTHROPIC_API,
    );
    let bridge = model("bridge", ClaudeBridge);

    // Nobody is charged: as without billing.
    let revision = draft(
        &[a.clone(), model("shown", Transport::ANTHROPIC_API)],
        &["shown"],
    )
    .await;
    let (status, _) = publish("publish", now(revision)).await.unwrap();
    assert_eq!(status, StatusCode::OK);
    let first = revision + 1;
    conn.quiet(Duration::from_millis(20)).await;
    world.sql("UPDATE billing_link SET state='charging'").await;

    let price = |id: &str, model: &str| json!({"entry_id":id,"model":model,"input":1});
    for (models, asked, priced, refused) in [
        // Another provider model under the old id.
        (
            vec![renamed.clone()],
            true,
            vec![price("a", "a-model")],
            true,
        ),
        (
            vec![renamed.clone()],
            true,
            vec![price("a", "other-model")],
            false,
        ),
        // New ones, of which only one is open to owners.
        (
            vec![
                renamed.clone(),
                model("b", Transport::ANTHROPIC_API),
                model("own", Local),
                bridge.clone(),
            ],
            true,
            vec![],
            true,
        ),
        // Nothing opens.
        (
            vec![renamed.clone(), model("own", Local), bridge.clone()],
            false,
            vec![],
            false,
        ),
    ] {
        let revision = draft(&models, &[]).await;
        let page = publish("publish", now(revision));
        if asked {
            let line = conn.expect("get_prices").await;
            let list = json!({"ok":true,"revision":4,"markup_bp":0,"saved_at":NOW,"entries":priced,
                "more":false});
            conn.reply(&line, list).await;
        }
        let (status, page) = page.await.unwrap();
        let expected = if refused {
            StatusCode::CONFLICT
        } else {
            StatusCode::OK
        };
        assert_eq!(status, expected, "{models:?}: {page}");
        if refused {
            let text = page["error"].as_str().unwrap();
            assert!(text.starts_with("Set a price before you publish"), "{text}");
        }
    }
    // No price opens a model whose stopped replies would be charged by an estimate, or one that
    // makes pictures, so billing is not asked. For administrators only both can be published.
    for (transport, capability, why) in [
        (Transport::DEEPSEEK, "text", "its provider doesn't report"),
        (Transport::OPENAI_API, "image", "it makes images"),
    ] {
        for closed in [false, true] {
            let mut entries = World::entries(&[renamed.clone(), model("odd", transport)]);
            let odd = entries.get_mut("odd").unwrap();
            odd.capabilities = [capability.to_owned()].into();
            odd.administrators_only = closed;
            let known = store.models_repository().platform_roster().await.unwrap();
            let known = known.unwrap().revision;
            let roster = store.mutate_platform_roster(known, Mutation::Draft { entries }, "admin");
            let revision = roster.await.unwrap().revision;
            let (status, page) = publish("publish", now(revision)).await.unwrap();
            if closed {
                assert_eq!(status, StatusCode::OK, "{page}");
            } else {
                assert_eq!(status, StatusCode::CONFLICT);
                let text = page["error"].as_str().unwrap();
                assert!(
                    text.contains("Administrators only") && text.contains(&format!("odd ({why}"))
                );
            }
        }
    }
    // Back to the first publication, which has a model that owners no longer see.
    let revision = draft(&[renamed.clone()], &[]).await;
    let back = json!({"expected_revision":revision,"revision":first});
    let page = publish("rollback", back.clone());
    let line = conn.expect("get_prices").await;
    let list =
        json!({"ok":true,"revision":4,"markup_bp":0,"saved_at":NOW,"entries":[],"more":false});
    conn.reply(&line, list).await;
    let (status, page) = page.await.unwrap();
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(page["error"].as_str().unwrap().ends_with(": a."), "{page}");

    // Billing is away: only what opens a model has to wait.
    drop(conn);
    drop(billing);
    world
        .until("SELECT lost_at IS NOT NULL FROM billing_link", 1)
        .await;
    let (status, _) = publish("rollback", back).await.unwrap();
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let revision = draft(&[renamed, model("c", Transport::ANTHROPIC_API)], &["c"]).await;
    let (status, _) = publish("publish", now(revision)).await.unwrap();
    assert_eq!(status, StatusCode::OK);
    let revision = draft(&[], &[]).await;
    let (status, _) = publish("publish", now(revision)).await.unwrap();
    assert_eq!(status, StatusCode::OK);
    world.stop().await;
}
