//! Every example of the contract (`billing-protocol-examples.json`), played against the app: for
//! billing's messages the app gives the example's answer, and it builds the example's lines itself.
//! What a working app never sends is in [`NEVER_SENT`] and [`ANSWER_ONLY`] with the reason.
use super::pretend::{Conn, Pretend};
use super::*;
use crate::plus_tier_moved_tests::{call, sign_in_as};
use std::collections::{BTreeSet, HashMap};
use webagent_app_access::billing::Group;

/// Examples that need a program with a fault, or the listening side: nothing to play here.
const NEVER_SENT: &[(&str, &str)] = &[
    ("hello:bad_request_second", "the app greets once"),
    ("older_app_refused", "an app of an earlier protocol"),
    (
        "hello_expected",
        "only the listening side waits for a greeting",
    ),
    (
        "owner_tiers_empty",
        "an administrator is always in the list",
    ),
    (
        "owner_tiers_bad_entry_skipped",
        "the app builds no such entry",
    ),
];

/// Examples whose request a working app never sends in that form. The app sends its own of that
/// type, gets the example's answer and must cope with it.
const ANSWER_ONLY: &[(&str, &str)] = &[
    ("hello:bad_request", "malformed"),
    ("hello:protocol_mismatch", "this app speaks protocol 2"),
    ("owner_tier:bad_request", "malformed"),
    ("owner_tier:source_none_above_free", "malformed"),
    ("owner_tiers:bad_request", "malformed"),
    (
        "owner_tiers:bad_request_page_missing",
        "pages go out in order",
    ),
    (
        "owner_tiers:unavailable",
        "an administrator is always in the list",
    ),
    ("usage_ready:bad_request", "malformed"),
    ("payment_link:bad_request", "malformed"),
    ("billing_details_link:bad_request", "malformed"),
];

/// Lists of one or two accounts cut into pages, as no list this short is. Played with enough
/// accounts by `connection_tests::a_long_list_is_cut_into_pages`.
const SHORT_PAGES: &[&str] = &[
    "owner_tiers",
    "owner_tiers_last_page",
    "tier_change_during_the_list",
];

/// What people's and administrators' pages ask for.
const PAGES: &[&str] = &[
    "service_status",
    "get_prices",
    "set_prices",
    "get_rates",
    "start_charging",
    "set_gift_allowance",
    "get_gift_allowances",
    "adjust_owner",
    "settle_held_payment",
    "clear_purchase_block",
    "no_such_message",
];

/// The examples with this installation's account ids.
fn examples(world: &World) -> Value {
    let text = include_str!("../../../crates/modules/access/tests/billing-protocol-examples.json");
    let text = text
        .replace("u_admin_example", "admin")
        .replace("u_owner_example", &world.owner)
        .replace("u_gift_example", &world.gift);
    serde_json::from_str(&text).unwrap()
}

fn list<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value[name].as_array().unwrap()
}

fn named<'a>(examples: &'a Value, group: &str, name: &str) -> &'a Value {
    let found = list(examples, group).iter().find(|e| e["name"] == name);
    found.unwrap_or_else(|| panic!("no example {name}"))
}

/// A line without what each side chooses itself; accounts and models in one order.
fn plain(line: &Value) -> Value {
    let mut line = line.clone();
    let fields = line.as_object_mut().unwrap();
    for name in ["v", "id", "re", "list_id"] {
        fields.remove(name);
    }
    for list in ["accounts", "open_models"] {
        if let Some(Value::Array(items)) = fields.get_mut(list) {
            items.sort_by_key(ToString::to_string);
        }
    }
    line
}

/// The app's answer against the example's. A page that ends early in the example may hold more.
fn same_answer(name: &str, got: &Value, wanted: &Value) {
    let (mut got, wanted) = (plain(got), plain(wanted));
    if wanted["more"] == true {
        let most = list(&wanted, "rows").len();
        got["rows"].as_array_mut().unwrap().truncate(most);
    }
    assert_eq!(got, wanted, "{name}");
}

async fn record(db: &SqlitePool, row: &Value) {
    let text = |name: &str| row[name].as_str().unwrap().to_owned();
    sqlx::query("INSERT OR REPLACE INTO catalog_calls VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
        .bind(row["seq"].as_i64())
        .bind(text("call_id"))
        .bind(text("owner"))
        .bind(text("agent"))
        .bind(text("requester"))
        .bind(text("entry_id"))
        .bind(text("model"))
        .bind(text("kind"))
        .bind(row["input"].as_i64())
        .bind(row["cached_input"].as_i64())
        .bind(row["cache_write"].as_i64())
        .bind(row["output"].as_i64())
        .bind(text("outcome"))
        .bind(row["estimated"].as_bool())
        .bind(row["cost_micros"].as_i64())
        .bind(row["billable"].as_bool())
        .bind(row["started_at"].as_i64())
        .bind(row["finished_at"].as_i64())
        .execute(db)
        .await
        .unwrap();
}

/// The call `seq`, of which only the id counts.
async fn position(world: &World, seq: i64, call_id: &str) {
    world
        .sql(&format!("DELETE FROM catalog_calls WHERE seq={seq}"))
        .await;
    world.calls(seq, seq, &world.owner, NOW - 5).await;
    world
        .sql(&format!(
            "UPDATE catalog_calls SET call_id='{call_id}' WHERE seq={seq}"
        ))
        .await;
}

async fn change(world: &World, line: &Value) {
    sqlx::query("INSERT OR IGNORE INTO tier_changes VALUES(?,?,?,?,?,?,?)")
        .bind(line["change"].as_i64())
        .bind(line["user"].as_str())
        .bind(line["tier"].as_str())
        .bind(line["source"].as_str())
        .bind(line["grant_until"].as_i64())
        .bind(line["paid_until"].as_i64())
        .bind(line["since"].as_i64())
        .execute(&world.app.store.accounts_pool)
        .await
        .unwrap();
}

impl World {
    /// Starts the service so that it has gone through its accounts and waits for billing, which
    /// does not run: from here on only the test changes what the app holds.
    async fn waiting() -> Self {
        let mut world = Self::still().await;
        let billing = Pretend::bind(&world.socket());
        world.start();
        billing.accept().await.expect("hello").await;
        world
    }

    /// Gives the app what it holds before `hello` and the list with `accounts`.
    async fn stage(&self, hello: &Value, accounts: &[Value], calls: &[Value]) {
        // The last connection's work has ended once the app has stored the connection as lost.
        self.until(
            "SELECT COUNT(*) FROM billing_link WHERE first_connected_at IS NOT NULL
                AND lost_at IS NULL",
            0,
        )
        .await;
        let reference = format!("{BILLING_ID}:grant:17");
        for user in [&self.owner, &self.gift] {
            self.app
                .store
                .end_paid_grant(user, &reference, 1)
                .await
                .unwrap();
            self.choose(user, "free").await;
            for account in accounts.iter().filter(|account| account["user"] == **user) {
                let source = account["source"].as_str().unwrap();
                if matches!(source, "grant" | "both") {
                    self.choose(user, account["tier"].as_str().unwrap()).await;
                }
                if let Some(until) = account["paid_until"].as_i64() {
                    self.pay(user, until, NOW).await;
                }
                sqlx::query("UPDATE account_tiers SET since=?,grant_until=? WHERE user_id=?")
                    .bind(account["since"].as_i64())
                    .bind(account["grant_until"].as_i64())
                    .bind(user)
                    .execute(&self.app.store.accounts_pool)
                    .await
                    .unwrap();
            }
        }
        self.sql("DELETE FROM tier_changes").await;
        self.sql(
            "DELETE FROM catalog_calls; DELETE FROM billing_applied;
            DELETE FROM billing_catalog_access; DELETE FROM admin_alerts;",
        )
        .await;
        for call in calls {
            record(self.pool(), call).await;
        }
        let confirmed = &hello["confirmed"];
        if let Some(call_id) = confirmed["call_id"].as_str() {
            let seq = confirmed["seq"].as_i64().unwrap();
            if !calls.iter().any(|call| call["seq"] == seq) {
                position(self, seq, call_id).await;
            }
        }
        let since = confirmed["charging_since"].as_i64();
        sqlx::query("UPDATE catalog_feed SET feed_id=?")
            .bind(hello["feed_id"].as_str())
            .execute(self.pool())
            .await
            .unwrap();
        sqlx::query(
            "UPDATE billing_link SET billing_id=?1,first_connected_at=CASE WHEN ?1 IS NULL
                THEN NULL ELSE 1 END,state=?2,charging_since=?3,prices_revision=?4,read_seq=?5,
                read_call_id=?6,check_reason=NULL,check_needed_at=NULL,
                clock_floor=NULL,alerted=0,offers=NULL,lost_at=NULL",
        )
        .bind(confirmed["billing_id"].as_str())
        .bind(confirmed["billing_id"].as_str().map(|_| match since {
            Some(_) => "charging",
            None => "waiting",
        }))
        .bind(since)
        .bind(confirmed["prices_revision"].as_i64().unwrap_or(0))
        .bind(confirmed["seq"].as_i64().unwrap_or(0))
        .bind(confirmed["call_id"].as_str())
        .execute(self.pool())
        .await
        .unwrap();
        sqlx::query("UPDATE tier_change_counter SET newest=?,kept=?")
            .bind(hello["newest_change"].as_i64())
            .bind(confirmed["billing_id"].is_string())
            .execute(&self.app.store.accounts_pool)
            .await
            .unwrap();
    }

    /// Sends what a page asks for and checks the line, billing's `reply` and what the page gets:
    /// through the administrator's route where a page can cause this request.
    async fn page(&self, conn: &mut Conn, name: &str, request: &Value, reply: &Value) {
        if let Some((method, path, body)) = route(request) {
            return self.route(conn, name, method, &path, body, reply).await;
        }
        let wire = self.hub.wire().expect("a connection");
        let kind = request["type"].as_str().unwrap().to_owned();
        let mut fields = request.clone();
        for name in ["v", "id", "type"] {
            fields.as_object_mut().unwrap().remove(name);
        }
        let asked = {
            let kind = kind.clone();
            tokio::spawn(async move { wire.request(Group::Pages, &kind, fields).await })
        };
        let line = conn.expect(&kind).await;
        assert_eq!(plain(&line), plain(request), "{name}");
        conn.reply(&line, plain(reply)).await;
        let answer = soon(name, asked).await.unwrap().unwrap();
        let mut got = Value::Object(answer.body);
        got["ok"] = json!(answer.ok);
        assert_eq!(got, plain(reply), "{name}");
    }

    /// [`Self::page`] through the route `path`; `body.line` is the example's request.
    async fn route(
        &self,
        conn: &mut Conn,
        name: &str,
        method: &'static str,
        path: &str,
        body: RouteBody,
        reply: &Value,
    ) {
        let token = sign_in_as(&self.app, "admin").await;
        let (app, path) = (self.app.clone(), format!("/api/v3/admin/billing{path}"));
        let RouteBody { sent, line } = body;
        let kind = line["type"].as_str().unwrap();
        let asked = tokio::spawn(async move { call(&app, method, &path, &token, sent).await });
        let got = conn.expect(kind).await;
        assert_eq!(plain(&got), line, "{name}");
        conn.reply(&got, plain(reply)).await;
        let (status, mut page) = soon(name, asked).await.unwrap();
        let mut wanted = plain(reply);
        let fields = wanted.as_object_mut().unwrap();
        fields.remove("ok");
        if kind == "service_status" {
            // Beside what the app knows itself, which is there without billing too.
            assert_eq!(status, StatusCode::OK, "{name}");
            assert_eq!(page["connected"], true);
            if reply["ok"] == true {
                assert_eq!(page["service"], wanted, "{name}");
            } else {
                assert_eq!(page["service_error"], reply["error"], "{name}");
            }
            return;
        }
        if reply["ok"] == true {
            fields.remove("more");
            assert_eq!((status, page), (StatusCode::OK, wanted), "{name}");
            return;
        }
        let error = reply["error"].as_str().unwrap();
        let refused = match error {
            "unavailable" | "not_ready" => StatusCode::SERVICE_UNAVAILABLE,
            _ => StatusCode::CONFLICT,
        };
        let message = page.as_object_mut().unwrap().remove("message");
        assert!(message.is_some_and(|message| message != ""), "{name}");
        assert_eq!((status, page), (refused, wanted), "{name}");
    }

    /// What a person gets who asks for a link, while billing answers with `reply`.
    async fn link(&self, conn: &mut Conn, request: &Value, reply: &Value) -> (StatusCode, Value) {
        let kind = request["type"].as_str().unwrap();
        // Only the person's own account is ever asked for.
        let user = request["user"].as_str().unwrap();
        let user = if user == self.gift { user } else { &self.owner };
        let token = sign_in_as(&self.app, user).await;
        let (wanted, offer) = match kind {
            "payment_link" => {
                let offer = request["offer"].as_str().unwrap_or("credit_5");
                (json!({"offer":offer}), json!(offer))
            }
            _ => (json!({"details":true}), Value::Null),
        };
        let app = self.app.clone();
        let asked = tokio::spawn(async move {
            call(&app, "POST", "/api/v3/billing/link", &token, wanted).await
        });
        let line = conn.expect(kind).await;
        assert_eq!(line["user"], user);
        assert_eq!(line["offer"], offer);
        conn.reply(&line, plain(reply)).await;
        soon("a link", asked).await.unwrap()
    }
}

/// What an administrator's page sends, and the line billing must get for it.
struct RouteBody {
    sent: Value,
    line: Value,
}

/// The administrator's route that causes `request`: method, path below `/admin/billing` and
/// body. `None`: no page can cause it.
fn route(request: &Value) -> Option<(&'static str, String, RouteBody)> {
    let mut line = plain(request);
    // Whatever account an example names there, the app names the signed-in administrator.
    if !line["by"].is_null() {
        line["by"] = json!("admin");
    }
    let mut sent = line.clone();
    let fields = sent.as_object_mut().unwrap();
    fields.remove("type");
    fields.remove("by");
    let mut in_path = |name: &str| fields.remove(name).unwrap().as_str().unwrap().to_owned();
    let (method, path) = match request["type"].as_str().unwrap() {
        "service_status" => ("GET", String::new()),
        "get_prices" if request["after"].is_null() => ("GET", "/prices".into()),
        "set_prices" => ("PUT", "/prices".into()),
        "start_charging" if request["open_models"].is_array() => {
            fields.remove("open_models");
            ("POST", "/start".into())
        }
        "set_gift_allowance" => ("PUT", format!("/gift-allowances/{}", in_path("user"))),
        "get_gift_allowances" if request["users"] != json!([]) => {
            let users: Vec<&str> = list(request, "users")
                .iter()
                .map(|user| user.as_str().unwrap())
                .collect();
            ("GET", format!("/gift-allowances?users={}", users.join(",")))
        }
        "adjust_owner" => ("POST", "/adjustments".into()),
        "settle_held_payment" => ("POST", format!("/held-payments/{}", in_path("held_id"))),
        "clear_purchase_block" => {
            let path = format!("/purchase-block/{}/clear", in_path("user"));
            ("POST", path)
        }
        _ => return None,
    };
    Some((method, path, RouteBody { sent, line }))
}

/// Calls in the answers of one connection's steps.
fn calls_in(steps: &[Value]) -> Vec<Value> {
    steps
        .iter()
        .filter_map(|step| step["line"]["rows"].as_array())
        .flatten()
        .cloned()
        .collect()
}

/// One sequence: the steps of a connection, and of the ones after it.
async fn play(world: &World, sequence: &Value) {
    let name = sequence["name"].as_str().unwrap();
    let steps = list(sequence, "steps");
    let first = steps
        .iter()
        .position(|step| step["line"]["type"] == "hello")
        .unwrap();
    let hello = &steps[first]["line"];
    let account_list = steps
        .iter()
        .find(|step| step["line"]["type"] == "owner_tiers")
        .map(|step| &step["line"])
        .unwrap();
    let newest = hello["newest_seq"].as_i64().unwrap();
    let (before, later): (Vec<Value>, Vec<Value>) = calls_in(steps)
        .into_iter()
        .partition(|call| call["seq"].as_i64().unwrap() <= newest);
    world
        .stage(hello, list(account_list, "accounts"), &before)
        .await;
    world
        .hub
        .set_clock(Some(account_list["as_of"].as_i64().unwrap()));
    // The call before the first page billing gets is there too.
    for (step, answer) in steps.iter().zip(&steps[1..]) {
        let line = &step["line"];
        if line["type"] == "read_usage" && answer["line"]["ok"] == true {
            let seq = line["after"].as_i64().unwrap();
            let known = format!("SELECT COUNT(*) FROM catalog_calls WHERE seq={seq}");
            if seq > 0 && seq <= newest && world.number(&known).await == 0 {
                position(world, seq, line["after_call_id"].as_str().unwrap()).await;
            }
        }
    }
    fill(world, &before, newest).await;
    // Changes that wait before the greeting; the others come later.
    let known = hello["newest_change"].as_i64().unwrap();
    for step in steps {
        let line = &step["line"];
        if line["type"] == "owner_tier" && line["change"].as_i64().unwrap() <= known {
            change(world, line).await;
        }
    }
    // What the example says is unchanged is there already.
    for (step, answer) in steps.iter().zip(&steps[1..]) {
        let line = &step["line"];
        if answer["line"]["result"] != "unchanged" {
            continue;
        }
        if line["type"] == "set_catalog_access" {
            world
                .sql(&format!(
                    "INSERT OR REPLACE INTO billing_catalog_access VALUES('{}',{},'none',1)",
                    line["user"].as_str().unwrap(),
                    line["allowed"]
                ))
                .await;
        }
        if line["type"] == "set_plan_summary" {
            let mut summary = plain(line);
            summary.as_object_mut().unwrap().remove("type");
            summary.as_object_mut().unwrap().remove("user");
            let own = world.app.store.for_user(&world.owner).await.unwrap();
            own.put("billing_plan_summary", &summary).await.unwrap();
        }
    }

    let mut billing = Some(Pretend::bind(&world.socket()));
    let mut conn: Option<Conn> = None;
    // The app's open requests by the example's ids, and its answers.
    let mut asked: HashMap<String, Value> = HashMap::new();
    let mut answers: HashMap<String, Value> = HashMap::new();
    let mut page: Option<(String, tokio::task::JoinHandle<_>)> = None;
    let mut changed = false;
    for (at, step) in steps.iter().enumerate() {
        if step["new_connection"] == true {
            let mut old = conn.take().unwrap();
            if name == "start_charging_answer_lost" {
                // Nobody knows whether billing charges now, so the app greets again by itself.
                old.closed().await;
                let (_, page) = page.take().unwrap();
                let unknown: Result<webagent_access::billing::wire::Answer, Unanswered> =
                    page.await.unwrap();
                assert_eq!(unknown.unwrap_err(), Unanswered::Unknown);
            }
            billing = Some(Pretend::bind(&world.socket()));
        }
        let Some(line) = step.get("line") else {
            continue;
        };
        let what = format!("{name}, step {at}");
        if step["from"] == "billing" {
            let conn = conn.as_mut().unwrap();
            if let Some(re) = line["re"].as_str() {
                conn.reply(&asked[re], plain(line)).await;
                if page.as_ref().is_some_and(|(id, _)| id == re) {
                    let (_, page) = page.take().unwrap();
                    let answer = soon(&what, page).await.unwrap().unwrap();
                    let mut got = Value::Object(answer.body);
                    got["ok"] = json!(answer.ok);
                    assert_eq!(got, plain(line), "{what}");
                }
            } else {
                let id = line["id"].as_str().unwrap();
                answers.insert(id.to_owned(), conn.ask(line).await);
            }
            continue;
        }
        if let Some(re) = line["re"].as_str() {
            same_answer(&what, &answers[re], line);
            continue;
        }
        let kind = line["type"].as_str().unwrap();
        if kind == "hello" {
            conn = Some(billing.take().unwrap().accept().await);
        }
        let conn = conn.as_mut().unwrap();
        if kind == "usage_ready" {
            for call in &later {
                record(world.pool(), call).await;
            }
        }
        if kind == "owner_tier" && !changed {
            changed = true;
            for step in steps.iter().filter(|s| s["line"]["type"] == "owner_tier") {
                change(world, &step["line"]).await;
            }
        }
        if PAGES.contains(&kind) {
            let wire = world.hub.wire().expect("a connection");
            let mut fields = plain(line);
            fields.as_object_mut().unwrap().remove("type");
            let kind = kind.to_owned();
            page = Some((
                line["id"].as_str().unwrap().to_owned(),
                tokio::spawn(async move { wire.request(Group::Pages, &kind, fields).await }),
            ));
        }
        let got = conn.expect(kind).await;
        assert_eq!(plain(&got), plain(line), "{what}");
        asked.insert(line["id"].as_str().unwrap().to_owned(), got);
        // An example without an answer to a tier change lets the app wait in vain.
        let unanswered = steps.get(at + 1).is_some_and(|next| {
            next["note"]
                .as_str()
                .is_some_and(|n| n.contains("No answer"))
        });
        if kind == "owner_tier" && unanswered {
            assert_eq!(world.number("SELECT COUNT(*) FROM tier_changes").await, 2);
        }
    }
    // An example that ends with billing's greeting: the app's list shows that it is stored.
    if steps
        .iter()
        .rfind(|step| step.get("line").is_some())
        .is_some_and(|step| step["line"]["protocol"] == 2)
    {
        conn.as_mut().unwrap().expect("owner_tiers").await;
    }
}

/// Where an example leaves out pages, there are calls between its last row and the newest one.
async fn fill(world: &World, calls: &[Value], newest: i64) {
    let last = calls.iter().filter_map(|call| call["seq"].as_i64()).max();
    let last = match last {
        Some(last) => last,
        None => world.number("SELECT max(seq) FROM catalog_calls").await,
    };
    for seq in last.max(0) + 1..=newest {
        sqlx::query(
            "INSERT OR IGNORE INTO catalog_calls
            SELECT ?1,'c_'||?1,owner_id,agent_id,requester_id,entry_id,model,kind,input,
                cached_input,cache_write,output,outcome,estimated,cost_micros,billable,
                started_at,finished_at FROM catalog_calls WHERE seq=?2",
        )
        .bind(seq)
        .bind(last)
        .execute(world.pool())
        .await
        .unwrap();
    }
}

#[tokio::test]
async fn the_sequences_run_as_the_contract_shows_them() {
    let mut world = World::waiting().await;
    // The one lost answer in them ends by itself.
    world.change(|settings| settings.request_timeout_seconds = 1);
    let examples = examples(&world);
    let mut played = 0;
    for sequence in list(&examples, "sequences") {
        let name = sequence["name"].as_str().unwrap();
        if NEVER_SENT.iter().any(|(never, _)| *never == name) || SHORT_PAGES.contains(&name) {
            continue;
        }
        play(&world, sequence).await;
        played += 1;
    }
    assert_eq!((played, list(&examples, "sequences").len()), (13, 15));
    world.stop().await;
}

/// The Model catalog in the examples of the start of charging.
fn example_models() -> [(String, String, Transport); 2] {
    [
        ("example_text", "example-text-1"),
        ("example_large", "example/large:2"),
    ]
    .map(|(id, model)| (id.into(), model.into(), Transport::ANTHROPIC_API))
}

/// The example's greeting, answered as the example does, with `accounts` in the list.
async fn open(world: &World, examples: &Value, accounts: &[Value], calls: &[Value]) -> Conn {
    let hello = named(examples, "messages", "hello");
    world.stage(&hello["request"], accounts, calls).await;
    let billing = Pretend::bind(&world.socket());
    let mut conn = billing.accept().await;
    let greeting = conn.expect("hello").await;
    conn.reply(&greeting, plain(&hello["reply"])).await;
    let list = conn.expect("owner_tiers").await;
    conn.reply(&list, json!({"ok":true,"result":"applied"}))
        .await;
    conn
}

#[tokio::test]
async fn every_message_is_built_and_answered_as_the_contract_shows_it() {
    let mut world = World::waiting().await;
    let examples = examples(&world);
    world.publish(&example_models()).await;
    let calls = calls_in(&[json!({"line":named(&examples, "messages", "read_usage")["reply"]})]);
    let mut played = BTreeSet::new();

    // The two greetings come first in a connection.
    for name in ["hello_first_contact", "hello"] {
        let example = named(&examples, "messages", name);
        let calls = if name == "hello" { &calls[..] } else { &[] };
        world.stage(&example["request"], &[], calls).await;
        let billing = Pretend::bind(&world.socket());
        let mut conn = billing.accept().await;
        let hello = conn.expect("hello").await;
        assert_eq!(plain(&hello), plain(&example["request"]), "{name}");
        conn.reply(&hello, plain(&example["reply"])).await;
        conn.expect("owner_tiers").await;
        let state = world.number("SELECT state='charging' FROM billing_link");
        assert_eq!(state.await == 1, name == "hello");
        played.insert(name);
    }

    let mut conn = open(&world, &examples, &[], &calls[..0]).await;
    for example in list(&examples, "messages") {
        let name = example["name"].as_str().unwrap();
        let (request, reply) = (&example["request"], &example["reply"]);
        let kind = request["type"].as_str().unwrap();
        let repeat = example.get("repeat");
        if played.contains(name)
            || SHORT_PAGES.contains(&name)
            || NEVER_SENT.iter().any(|(never, _)| *never == name)
        {
            continue;
        }
        played.insert(name);
        if example["from"] == "billing" {
            match name {
                "read_usage_from_start" => {
                    // Enough calls that the first page is full.
                    record(world.pool(), &list(reply, "rows")[0]).await;
                    world.calls(2, 400, &world.owner, NOW - 5).await;
                }
                // Billing asks again for one that still runs.
                "end_grant_older_one_runs" => {
                    let grant = &named(&examples, "messages", "grant_tier")["request"];
                    assert_eq!(conn.ask(grant).await["result"], "applied");
                }
                _ => {}
            }
            same_answer(name, &conn.ask(request).await, reply);
            if let Some(repeat) = repeat {
                let got = conn.ask(&repeat["request"]).await;
                same_answer(name, &got, &repeat["reply"]);
            }
            continue;
        }
        match kind {
            "owner_tier" => {
                change(&world, request).await;
                let mut replies = vec![reply.clone()];
                if let Some(repeat) = repeat {
                    // Billing took it, but the app heard nothing usable and sends the same.
                    replies = vec![
                        json!({"ok":false,"error":"unavailable"}),
                        repeat["reply"].clone(),
                    ];
                }
                for reply in replies {
                    let line = conn.expect(kind).await;
                    assert_eq!(plain(&line), plain(request), "{name}");
                    conn.reply(&line, plain(&reply)).await;
                }
                world.until("SELECT COUNT(*) FROM tier_changes", 0).await;
            }
            "usage_ready" => {
                // The newest first, so that it is the one announced.
                for call in calls.iter().rev() {
                    record(world.pool(), call).await;
                }
                for reply in [reply, &repeat.unwrap()["reply"]] {
                    let line = loop {
                        // Unread calls were announced again before these were there.
                        let line = conn.expect(kind).await;
                        if line["newest_seq"] == request["newest_seq"] {
                            break line;
                        }
                        conn.reply(&line, json!({"ok":true})).await;
                    };
                    assert_eq!(plain(&line), plain(request), "{name}");
                    conn.reply(&line, plain(reply)).await;
                }
            }
            "payment_link" | "billing_details_link" => {
                let (status, body) = world.link(&mut conn, request, reply).await;
                assert_eq!(status, StatusCode::OK);
                assert_eq!(
                    body,
                    json!({"url":reply["url"],"expires_at":reply["expires_at"]})
                );
            }
            _ => {
                assert!(PAGES.contains(&kind), "{name}: who sends {kind}?");
                world.page(&mut conn, name, request, reply).await;
                if let Some(repeat) = repeat {
                    world
                        .page(&mut conn, name, &repeat["request"], &repeat["reply"])
                        .await;
                }
            }
        }
    }
    assert_eq!((played.len(), list(&examples, "messages").len()), (40, 44));
    world.stop().await;
}

/// The table a message needs, so that taking it away is a storage fault for that message.
fn table_of(kind: &str) -> (&'static str, bool) {
    match kind {
        "read_usage" => ("catalog_calls", false),
        "offers" => ("billing_link", false),
        "set_catalog_access" => ("billing_catalog_access", false),
        "grant_tier" | "end_grant" => ("user_accounts", false),
        "add_admin_alert" => ("admin_alerts", false),
        "add_notice" => ("user_notices", true),
        "set_plan_summary" => ("docs", true),
        _ => panic!("{kind}"),
    }
}

/// What the page of a person reads when billing answers a link with `code`.
fn link_status(code: &str) -> StatusCode {
    match code {
        "bad_request" | "unavailable" | "not_ready" => StatusCode::SERVICE_UNAVAILABLE,
        "too_many_requests" => StatusCode::TOO_MANY_REQUESTS,
        _ => StatusCode::CONFLICT,
    }
}

/// Takes the tier changes that billing's own grants made, so that none comes between two examples.
async fn take_changes(world: &World, conn: &mut Conn) {
    while world.number("SELECT COUNT(*) FROM tier_changes").await > 0 {
        let change = conn.expect("owner_tier");
        if let Ok(change) = tokio::time::timeout(Duration::from_millis(50), change).await {
            conn.reply(&change, json!({"ok":true,"result":"applied"}))
                .await;
        }
    }
}

#[tokio::test]
async fn every_error_is_given_and_taken_as_the_contract_shows_it() {
    let mut world = World::waiting().await;
    let examples = examples(&world);
    world.publish(&example_models()).await;
    let owner = json!({"user":world.owner,"tier":"plus","source":"paid","grant_until":null,
        "paid_until":1_801_126_800_i64,"since":NOW});
    let calls = calls_in(&[json!({"line":named(&examples, "messages", "read_usage")["reply"]})]);
    let mut conn = open(&world, &examples, &[], &calls).await;
    let mut played = 0;
    let mut opening = Vec::new();
    for example in list(&examples, "errors") {
        let name = example["name"].as_str().unwrap();
        if NEVER_SENT.iter().any(|(never, _)| *never == name) {
            continue;
        }
        played += 1;
        take_changes(&world, &mut conn).await;
        let (request, reply) = (&example["request"], &example["reply"]);
        let kind = request["type"].as_str().unwrap();
        let error = reply["error"].as_str().unwrap();
        if matches!(kind, "hello" | "owner_tiers") {
            opening.push(example);
            continue;
        }
        if example["from"] == "billing" {
            if error == "unavailable" {
                let (table, own) = table_of(kind);
                let store = world.app.store.for_user(&world.owner).await.unwrap();
                let pool = if own {
                    &store.pool
                } else {
                    world.pool_of(table)
                };
                let move_table = |from: &str, to: &str| {
                    let sql = format!("ALTER TABLE {from} RENAME TO {to}");
                    async move { sqlx::raw_sql(&sql).execute(pool).await.unwrap() }
                };
                // A name of its own each time: a pooled connection may still know the last one.
                let gone = format!("gone_{played}");
                move_table(table, &gone).await;
                same_answer(name, &conn.ask(request).await, reply);
                move_table(&gone, table).await;
                // The same again once it works.
                assert_eq!(conn.ask(request).await["ok"], true, "{name}");
                continue;
            }
            if name == "read_usage:position_lost" {
                world.sql("DELETE FROM catalog_calls WHERE seq=12345").await;
            }
            if name == "grant_tier:reference_conflict" {
                let grant = &named(&examples, "messages", "grant_tier")["request"];
                assert_eq!(conn.ask(grant).await["ok"], true);
            }
            same_answer(name, &conn.ask(request).await, reply);
            continue;
        }
        let answer_only = ANSWER_ONLY.iter().any(|(only, _)| *only == name);
        match kind {
            "owner_tier" => {
                let sent = &named(&examples, "messages", "owner_tier")["request"];
                change(&world, sent).await;
                let alerts = world.alerts("billing_tier_refused").await;
                world
                    .sql("DELETE FROM billing_applied WHERE kind='billing_tier_refused'")
                    .await;
                let line = conn.expect(kind).await;
                assert_eq!(plain(&line), plain(sent), "{name}");
                conn.reply(&line, plain(reply)).await;
                if answer_only {
                    // Given up, told, and repaired by the complete list.
                    let list = conn.expect("owner_tiers").await;
                    conn.reply(&list, json!({"ok":true})).await;
                    assert_eq!(world.alerts("billing_tier_refused").await, alerts + 1);
                } else {
                    let line = conn.expect(kind).await;
                    assert_eq!(plain(&line), plain(sent), "{name}");
                    conn.reply(&line, json!({"ok":true,"result":"applied"}))
                        .await;
                }
                world.until("SELECT COUNT(*) FROM tier_changes", 0).await;
            }
            "usage_ready" => {
                world.sql("DELETE FROM catalog_calls").await;
                world.calls(12_348, 12_348, &world.owner, NOW - 5).await;
                let line = conn.expect(kind).await;
                conn.reply(&line, plain(reply)).await;
                // The connection stays, and the app says it again.
                conn.expect(kind).await;
                for call in &calls {
                    record(world.pool(), call).await;
                }
                position(&world, 12_345, "c_b0a3581d58160531a44e1423").await;
            }
            "payment_link" | "billing_details_link" => {
                let (status, body) = world.link(&mut conn, request, reply).await;
                assert_eq!(status, link_status(error), "{name}: {body}");
                assert!(body["message"].is_string(), "{name}");
                if status != StatusCode::SERVICE_UNAVAILABLE {
                    assert_eq!(body["error"], error);
                    assert_eq!(body["retry_after_seconds"], reply["retry_after_seconds"]);
                }
            }
            _ => {
                assert!(!answer_only, "{name}");
                world.page(&mut conn, name, request, reply).await;
                if error == "revision_conflict" && reply["revision"].is_i64() {
                    let sql = "SELECT prices_revision FROM billing_link";
                    assert_eq!(world.number(sql).await, 6);
                }
            }
        }
    }

    // What ends a connection, or belongs to its beginning.
    drop(conn);
    for example in opening {
        let name = example["name"].as_str().unwrap();
        let reply = &example["reply"];
        let hello = named(&examples, "messages", "hello");
        world
            .stage(&hello["request"], std::slice::from_ref(&owner), &calls)
            .await;
        let billing = Pretend::bind(&world.socket());
        let mut conn = billing.accept().await;
        let line = conn.expect("hello").await;
        assert_eq!(plain(&line), plain(&hello["request"]), "{name}");
        if example["type"] == "hello" {
            conn.reply(&line, plain(reply)).await;
            conn.closed().await;
            // Nothing of the answer counts, and the app tries again.
            billing.accept().await.expect("hello").await;
            let mismatch = name == "hello:protocol_mismatch";
            let alerts = world.alerts("billing_protocol").await;
            assert_eq!(alerts, i64::from(mismatch), "{name}");
            continue;
        }
        conn.reply(&line, plain(&hello["reply"])).await;
        let line = conn.expect("owner_tiers").await;
        conn.reply(&line, plain(reply)).await;
        // A new list with its own name.
        let again = conn.expect("owner_tiers").await;
        assert_ne!(again["list_id"], line["list_id"], "{name}");
        let refused = i64::from(reply["error"] == "bad_request");
        assert_eq!(
            world.alerts("billing_list_refused").await,
            refused,
            "{name}"
        );
    }
    assert_eq!((played, list(&examples, "errors").len()), (103, 104));
    world.stop().await;
}

/// A line that cannot be read ends the connection; the app connects again.
#[tokio::test]
async fn an_unreadable_line_ends_the_connection() {
    let mut world = World::waiting().await;
    let examples = examples(&world);
    let billing = Pretend::bind(&world.socket());
    let mut played = 0;
    for example in list(&examples, "closes") {
        if example["after_hello"] == false {
            assert!(NEVER_SENT
                .iter()
                .any(|(never, _)| *never == example["reason"]));
            continue;
        }
        let mut conn = world.connect(&billing, "charging").await;
        let mut line = if let Some(hex) = example["line_hex"].as_str() {
            (0..hex.len() / 2)
                .map(|at| u8::from_str_radix(&hex[2 * at..2 * at + 2], 16).unwrap())
                .collect()
        } else if let Some(repeat) = example.get("line_repeat") {
            let times = usize::try_from(repeat["times"].as_u64().unwrap()).unwrap();
            repeat["text"].as_str().unwrap().repeat(times).into_bytes()
        } else {
            example["line"].as_str().unwrap().as_bytes().to_vec()
        };
        line.push(b'\n');
        conn.raw(&line).await;
        conn.closed().await;
        played += 1;
    }
    // One byte less is still a line, of a version nobody speaks: it ends the connection too, but
    // a message of the longest length does not.
    let mut conn = world.connect(&billing, "charging").await;
    let empty = r#"{"v":2,"id":"long","type":"example_unknown","text":""}"#;
    let text = "x".repeat(65_535 - empty.len());
    let long = json!({"v":2,"id":"long","type":"example_unknown","text":text});
    assert_eq!(long.to_string().len(), 65_535);
    assert_eq!(conn.ask(&long).await["error"], "unknown_type");
    assert_eq!((played, list(&examples, "closes").len()), (9, 10));
    world.stop().await;
}
