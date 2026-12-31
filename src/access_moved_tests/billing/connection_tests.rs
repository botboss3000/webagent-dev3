//! The connection under faults, restarts, long lists and many people at once.
use super::pretend::Conn;
use super::*;
use crate::plus_tier_moved_tests::{call, owned_agent, sign_in_as};
use std::collections::BTreeSet;
use std::io::Write;
use std::sync::atomic::Ordering;
use webagent_access::billing_link::{CatalogReason, OwnerCatalog};
use webagent_app_access::billing::Group;
use webagent_app_access::phase3_api::PAID_END_DUE;
use webagent_notifications_host_storage::UserNotices;
use webagent_storage::statement_trace;

const RATES: &str = "/api/v3/billing/rates";
const LINK: &str = "/api/v3/billing/link";
const HOUR: i64 = 3_600;

fn real_now() -> i64 {
    i64::try_from(crate::now()).unwrap()
}

impl World {
    /// Starts the service and connects as a billing program in `state`.
    pub(super) async fn connected(state: &str) -> (Self, Pretend, Conn) {
        let mut world = Self::still().await;
        let billing = Pretend::bind(&world.socket());
        world.start();
        let conn = world.connect(&billing, state).await;
        (world, billing, conn)
    }

    /// Whether a call on `agent` may start now for `user`, whose owner may use catalog models.
    async fn catalog(&self, user: &str, agent: &str) -> OwnerCatalog {
        let access = self.app.store.live_access(user, agent).await.unwrap();
        access.owner_catalog
    }

    /// An agent of the owner's, for whom the administrator switched catalog models on.
    async fn agent(&self) -> String {
        self.app
            .store
            .set_catalog_models(&self.owner, Some(true))
            .await
            .unwrap();
        owned_agent(&self.app, &self.owner).await
    }

    async fn insert_change(&self, change: i64, user: &str) {
        self.sql(&format!(
            "INSERT INTO tier_changes VALUES({change},'{user}','plus','grant',NULL,NULL,{NOW})"
        ))
        .await;
    }
}

/// Takes a list from the app that begins with `page`, confirming each page.
async fn whole_list(conn: &mut Conn, mut page: Value) -> Vec<Value> {
    let mut accounts = Vec::new();
    let list_id = page["list_id"].clone();
    for number in 1.. {
        assert_eq!(
            (&page["page"], &page["list_id"]),
            (&json!(number), &list_id)
        );
        accounts.extend(page["accounts"].as_array().unwrap().iter().cloned());
        conn.reply(&page, json!({"ok":true})).await;
        if page["more"] == false {
            break;
        }
        page = conn.expect("owner_tiers").await;
    }
    accounts
}

/// The first connection on which the app greets: those from before a repair end without.
async fn greeted(billing: &Pretend) -> Conn {
    loop {
        let mut conn = billing.accept().await;
        if let Some(hello) = conn.next().await {
            conn.reply(&hello, greeting(BILLING_ID, "charging")).await;
            return conn;
        }
    }
}

/// Reads every call after `after` as billing does. Returns the ids and the number of pages.
async fn read_calls(conn: &mut Conn, mut after: i64, mut call_id: Value) -> (Vec<String>, usize) {
    let (mut found, mut pages) = (Vec::new(), 0);
    loop {
        let fields = json!({"after":after,"after_call_id":call_id});
        let page = conn.request("read_usage", fields).await;
        assert_eq!(page["ok"], true, "{page}");
        let rows = page["rows"].as_array().unwrap();
        let Some(last) = rows.last() else {
            return (found, pages);
        };
        pages += 1;
        after = last["seq"].as_i64().unwrap();
        call_id = last["call_id"].clone();
        found.extend(
            rows.iter()
                .map(|r| r["call_id"].as_str().unwrap().to_owned()),
        );
    }
}

/// `Conn` checks that no page is above 48,000 bytes and no line above the limit.
#[tokio::test]
async fn a_long_list_is_cut_into_pages() {
    let mut world = World::still().await;
    let billing = Pretend::bind(&world.socket());
    world.start();
    billing.accept().await.expect("hello").await;
    world
        .sql(
            "WITH RECURSIVE n(k) AS (SELECT 1 UNION ALL SELECT k+1 FROM n WHERE k<5000)
            INSERT INTO account_tiers(user_id,tier_id,admin_tier,since)
            SELECT printf('u_%062d',k),'plus','plus',1700000000 FROM n",
        )
        .await;
    let (mut conn, _) = world.greet(&billing, "charging").await;
    let first = conn.expect("owner_tiers").await;
    assert_eq!(first["more"], true);
    // A change while the list is on its way goes before the next page and does not end it.
    world.insert_change(7, &world.gift).await;
    conn.reply(&first, json!({"ok":true})).await;
    let change = conn.expect("owner_tier").await;
    assert_eq!(change["change"], 7);
    conn.reply(&change, json!({"ok":true})).await;
    let mut second = conn.expect("owner_tiers").await;
    assert_eq!(
        (&second["page"], &second["list_id"]),
        (&json!(2), &first["list_id"])
    );
    assert_eq!(second["as_of"], first["as_of"]);
    let mut users: Vec<Value> = first["accounts"].as_array().unwrap().clone();
    // The rest, counted from this page.
    loop {
        users.extend(second["accounts"].as_array().unwrap().iter().cloned());
        conn.reply(&second, json!({"ok":true})).await;
        if second["more"] == false {
            break;
        }
        second = conn.expect("owner_tiers").await;
    }
    let names: BTreeSet<&str> = users.iter().map(|a| a["user"].as_str().unwrap()).collect();
    assert_eq!((users.len(), names.len()), (5_001, 5_001));

    // Calls with the longest names there are: each once, whatever the page.
    let (word, model) = ("w".repeat(64), "m".repeat(128));
    world.calls(1, 5_000, &word, NOW - 5).await;
    world
        .sql(&format!(
            "UPDATE catalog_calls SET agent_id='{word}',entry_id='{word}',model='{model}',
                call_id=printf('c_%062d',seq)"
        ))
        .await;
    let (calls, pages) = read_calls(&mut conn, 0, Value::Null).await;
    let once: BTreeSet<&String> = calls.iter().collect();
    assert_eq!((calls.len(), once.len()), (5_000, 5_000));
    assert!(pages > 40, "{pages}");
    assert_eq!(
        world.number("SELECT read_seq FROM billing_link").await,
        5_000
    );
    world.stop().await;
}

/// Billing takes an account it does not see for Free, so no list is better than half a one.
#[tokio::test]
async fn an_unreadable_account_keeps_the_app_from_connecting() {
    let mut world = World::still().await;
    let billing = Pretend::bind(&world.socket());
    let stored: Vec<u8> = sqlx::query_scalar("SELECT value FROM user_accounts WHERE user_id=?")
        .bind(&world.gift)
        .fetch_one(&world.app.store.accounts_pool)
        .await
        .unwrap();
    let (pool, gift) = (world.app.store.accounts_pool.clone(), world.gift.clone());
    let write = |value: Vec<u8>| {
        let write = sqlx::query("UPDATE user_accounts SET value=? WHERE user_id=?");
        write.bind(value).bind(&gift).execute(&pool)
    };
    write(b"unreadable".to_vec()).await.unwrap();
    // The list of who has which tier is empty, as before the first start with it.
    world.sql("DELETE FROM account_tiers").await;
    world.start();
    billing.accept().await.closed().await;
    billing.accept().await.closed().await;
    assert_eq!(world.alerts("billing_accounts").await, 1);
    write(stored).await.unwrap();
    let mut conn = greeted(&billing).await;
    let page = conn.expect("owner_tiers").await;
    let accounts = whole_list(&mut conn, page).await;
    // Filled again, the administrator included.
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0]["user"], "admin");
    world.stop().await;
}

/// Connecting, and billing's switch, change no right: nobody's running work is touched.
#[tokio::test]
async fn reconnects_and_switches_change_no_right() {
    let (mut world, billing, mut conn) = World::connected("charging").await;
    let agent = owned_agent(&world.app, &world.owner).await;
    let state = || async {
        let access = world
            .app
            .store
            .live_access(&world.owner, &agent)
            .await
            .unwrap();
        let account = account(&world.app, &world.owner).await;
        let sql = "SELECT COALESCE(sum(auth_epoch),0) FROM user_accounts";
        (
            access.revision.clone(),
            access.context_fingerprint(),
            account["access_revision"].clone(),
            account["generation"].clone(),
            world.number(sql).await,
        )
    };
    let before = state().await;
    let switch = json!({"user":world.owner,"allowed":true,"reason":"none"});
    conn.request("set_catalog_access", switch).await;
    assert!(world.catalog(&world.owner, &agent).await.allowed);
    for allowed in [false, true, false] {
        drop(conn);
        conn = world.connect(&billing, "charging").await;
        let reason = if allowed { "none" } else { "used_up" };
        let switch = json!({"user":world.owner,"allowed":allowed,"reason":reason});
        assert_eq!(
            conn.request("set_catalog_access", switch).await["result"],
            "applied"
        );
        let now = world.catalog(&world.owner, &agent).await;
        assert_eq!((now.allowed, now.billable), (allowed, true));
    }
    assert_eq!(state().await, before);
    // Billing's own "off" is named as such.
    let now = world.catalog(&world.owner, &agent).await;
    assert_eq!(now.reason, Some(CatalogReason::UsedUp));
    world.stop().await;
}

/// The three beginnings of the clock: 10 minutes until administrators are told, once, and 60
/// until catalog models pause for everybody but them. Then everything goes on by itself.
#[tokio::test]
async fn catalog_models_pause_after_an_hour_without_progress() {
    for beginning in ["lost", "check_needed", "unread"] {
        let mut world = World::still().await;
        let agent = world.agent().await;
        let billing = Pretend::bind(&world.socket());
        world.start();
        // The pause is judged by the real time, so the beginning lies in the past.
        let start = real_now() - HOUR + 300;
        world.hub.set_clock(Some(start));
        let state = if beginning == "check_needed" {
            beginning
        } else {
            "charging"
        };
        let mut conn = Some(world.connect(&billing, state).await);
        let mut billing = Some(billing);
        if beginning == "lost" {
            (billing, conn) = (None, None);
            world
                .until(&format!("SELECT lost_at={start} FROM billing_link"), 1)
                .await;
        }
        if beginning == "unread" {
            world.calls(1, 3, &world.owner, start).await;
        }
        let alerts = "SELECT COUNT(*) FROM admin_alerts WHERE kind='billing_unreachable'";
        world.hub.set_clock(Some(start + 599));
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(world.number(alerts).await, 0, "{beginning}");
        world.hub.set_clock(Some(start + 600));
        world.until(alerts, 1).await;
        let now = world.catalog(&world.owner, &agent).await;
        assert!(now.allowed && now.billable, "{beginning}: {now:?}");

        // The API starts again meanwhile: the clock goes on.
        if beginning == "lost" {
            world.stop().await;
            world.start();
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
        // Ten minutes later, as the stored times see it.
        world
            .sql(
                "UPDATE billing_link SET lost_at=lost_at-600,check_needed_at=check_needed_at-600,
                    clock_floor=clock_floor-600;
                UPDATE catalog_calls SET finished_at=finished_at-600;",
            )
            .await;
        let now = world.catalog(&world.owner, &agent).await;
        assert_eq!(now.reason, Some(CatalogReason::BillingAway), "{beginning}");
        assert!(!now.allowed && now.included && now.billable, "{beginning}");
        assert!(world.catalog("admin", "shared_default").await.allowed);
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(world.number(alerts).await, 1, "{beginning}");

        match beginning {
            "unread" => {
                let conn = conn.as_mut().unwrap();
                assert_eq!(read_calls(conn, 0, Value::Null).await.0.len(), 3);
            }
            "lost" => {
                billing = Some(Pretend::bind(&world.socket()));
                conn = Some(world.connect(billing.as_ref().unwrap(), "charging").await);
            }
            _ => {
                drop(conn.take());
                conn = Some(world.connect(billing.as_ref().unwrap(), "charging").await);
            }
        }
        assert!(
            world.catalog(&world.owner, &agent).await.allowed,
            "{beginning}"
        );
        world.until("SELECT alerted FROM billing_link", 0).await;
        drop((conn, billing));
        world.stop().await;
    }
}

/// Reading old calls page by page moves the clock with every page; that is one alert, not ten.
#[tokio::test]
async fn working_off_a_backlog_raises_one_alert() {
    let (mut world, _billing, mut conn) = World::connected("charging").await;
    world.calls(1, 1_500, &world.owner, NOW - 1_200).await;
    world
        .sql(
            "UPDATE catalog_calls SET finished_at=finished_at+seq/10;
            UPDATE billing_link SET clock_floor=NULL;",
        )
        .await;
    world.until("SELECT alerted FROM billing_link", 1).await;
    let (calls, pages) = read_calls(&mut conn, 0, Value::Null).await;
    assert_eq!(calls.len(), 1_500);
    assert!(pages >= 9, "{pages}");
    world.until("SELECT alerted FROM billing_link", 0).await;
    assert_eq!(world.alerts("billing_unreachable").await, 1);
    world.stop().await;
}

/// The three cases of the settings, and a day without billing.
#[tokio::test]
async fn the_settings_are_followed_while_the_app_runs() {
    let mut world = World::still().await;
    let agent = world.agent().await;
    let now = real_now();
    world.hub.set_clock(Some(now - 86_400));
    let billing = Pretend::bind(&world.socket());
    world.start();
    let mut conn = world.connect(&billing, "charging").await;
    world.calls(1, 2, &world.owner, now - 86_400).await;

    // A file that is missing or broken is a fault, not a decision: everything stays.
    let known = world.settings.lock().unwrap().take();
    conn.quiet(Duration::from_millis(80)).await;
    *world.settings.lock().unwrap() = known;

    // Null: the connection ends, nothing is billed, and no clock runs.
    let path = world.socket().to_str().unwrap().to_owned();
    world.change(|settings| settings.socket_path = None);
    conn.closed().await;
    world
        .until(
            "SELECT switched_on=0 AND lost_at IS NULL FROM billing_link",
            1,
        )
        .await;
    let off = world.catalog(&world.owner, &agent).await;
    assert!(off.allowed && !off.billable && !off.charged);
    assert!(!billing.connects_within(Duration::from_millis(80)).await);
    let token = sign_in_as(&world.app, &world.owner).await;
    let (_, page) = call(&world.app, "GET", "/api/v3/billing", &token, Value::Null).await;
    assert_eq!(
        (&page["configured"], &page["connected"]),
        (&json!(false), &json!(false))
    );

    // On again a day later, while billing does not run and the old calls are still unread: the
    // clock begins now, for the lost connection and for those calls.
    drop(billing);
    for state in ["charging", "check_needed"] {
        world.change(|settings| settings.socket_path = None);
        world.until("SELECT switched_on FROM billing_link", 0).await;
        world
            .sql(&format!("UPDATE billing_link SET state='{state}'"))
            .await;
        world.hub.set_clock(Some(now));
        world.change(|settings| settings.socket_path = Some(path.clone()));
        world.until("SELECT switched_on FROM billing_link", 1).await;
        world
            .until(&format!("SELECT lost_at={now} FROM billing_link"), 1)
            .await;
        let on = world.catalog(&world.owner, &agent).await;
        assert!(on.allowed && on.billable, "{state}: {on:?}");
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(world.alerts("billing_unreachable").await, 0);
    }

    // Another path while the app runs.
    let other = world.root.path().join("other.sock");
    let billing = Pretend::bind(&other);
    world.change(|settings| settings.socket_path = Some(other.to_str().unwrap().into()));
    let mut conn = world.connect(&billing, "charging").await;
    // Other minutes do not end the connection.
    world.change(|settings| settings.pause_after_minutes = 90);
    world
        .until("SELECT pause_after FROM billing_link", 90)
        .await;
    conn.quiet(Duration::from_millis(80)).await;
    world.stop().await;
}

/// An installation that never connected goes on as without billing, whatever its settings name.
#[tokio::test]
async fn a_foreign_socket_changes_nothing() {
    let mut world = World::still().await;
    let billing = Pretend::bind(&world.socket());
    let uid = world.settings.lock().unwrap().as_ref().unwrap().service_uid;
    world.change(|settings| settings.service_uid = uid.map(|uid| uid + 1));
    let agent = world.agent().await;
    world.start();
    let mut conn = billing.accept().await;
    // Nothing is said to a program of another account.
    conn.closed().await;
    world.choose(&world.gift, "plus").await;
    let own = world.catalog(&world.owner, &agent).await;
    assert!(own.allowed && !own.billable && !own.charged);
    for sql in [
        "SELECT COUNT(*) FROM tier_changes",
        "SELECT COUNT(*) FROM billing_link WHERE first_connected_at IS NOT NULL OR lost_at IS NOT NULL",
        "SELECT COUNT(*) FROM admin_alerts WHERE kind LIKE 'billing_%'",
    ] {
        assert_eq!(world.number(sql).await, 0, "{sql}");
    }
    world.change(|settings| settings.service_uid = uid);
    let mut conn = greeted(&billing).await;
    let page = conn.expect("owner_tiers").await;
    assert_eq!(whole_list(&mut conn, page).await.len(), 2);
    world.stop().await;
}

/// As the settings are shipped: no path. Nothing is read or written while the app runs, and no
/// call is billable.
#[tokio::test]
async fn without_a_path_the_connection_costs_nothing() {
    let mut world = World::still().await;
    world.change(|settings| settings.socket_path = None);
    let agent = world.agent().await;
    world.start();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let statements = statement_trace::counter();
    statement_trace::attach_pool(world.pool(), statements)
        .await
        .unwrap();
    statements.store(0, Ordering::Relaxed);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(statements.load(Ordering::Relaxed), 0);
    let own = world.catalog(&world.owner, &agent).await;
    assert!(own.allowed && !own.billable && !own.charged && !own.paying);
    let link = "SELECT switched_on=0 AND first_connected_at IS NULL AND state IS NULL
        AND billing_id IS NULL AND read_seq=0 FROM billing_link";
    assert_eq!(world.number(link).await, 1);
    world.choose(&world.gift, "plus").await;
    assert_eq!(world.number("SELECT COUNT(*) FROM tier_changes").await, 0);
    world.stop().await;
}

/// Both grants ended while the API did not run: two changes, each at its own time, then none.
#[tokio::test]
async fn grants_that_ended_meanwhile_are_two_changes() {
    let (mut world, billing, conn) = World::connected("charging").await;
    world.choose(&world.owner, "plus").await;
    let (first, second) = (real_now() + 1_000, real_now() + 2_000);
    world.pay(&world.owner, first, NOW).await;
    webagent_engine::due::set(
        world.pool(),
        &world.owner,
        PAID_END_DUE,
        Some(first.unsigned_abs()),
    )
    .await
    .unwrap();
    let known = account(&world.app, &world.owner).await["access_revision"]
        .as_u64()
        .unwrap();
    world
        .app
        .store
        .update_account_tier(
            &world.owner,
            known,
            AccountStatus::Active,
            "plus",
            Some(second.unsigned_abs()),
        )
        .await
        .unwrap();
    world.stop().await;
    drop(conn);
    world.sql("DELETE FROM tier_changes").await;
    world.hub.set_clock(Some(second + 5_000));
    world.start();
    let (mut conn, _) = world.greet(&billing, "charging").await;
    let mut seen = Vec::new();
    for _ in 0..2 {
        let change = conn.expect("owner_tier").await;
        conn.reply(&change, json!({"ok":true})).await;
        seen.push((change["tier"].clone(), change["since"].as_i64().unwrap()));
    }
    assert_eq!(seen, [(json!("plus"), first), (json!("free"), second)]);
    let page = conn.expect("owner_tiers").await;
    assert_eq!(whole_list(&mut conn, page).await.len(), 1);
    conn.quiet(Duration::from_millis(80)).await;
    world.stop().await;
}

/// A database that another program holds: nothing is written, and the repeat works.
#[tokio::test]
async fn a_locked_database_is_unavailable_and_loses_nothing() {
    let (mut world, _billing, mut conn) = World::connected("charging").await;
    let switch = json!({"user":world.owner,"allowed":false,"reason":"used_up"});
    let mut holder = world.pool().acquire().await.unwrap();
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *holder)
        .await
        .unwrap();
    let refused = conn.request("set_catalog_access", switch.clone()).await;
    assert_eq!(refused, json!({"ok":false,"error":"unavailable"}));
    sqlx::query("ROLLBACK").execute(&mut *holder).await.unwrap();
    drop(holder);
    assert_eq!(
        world
            .number("SELECT COUNT(*) FROM billing_catalog_access")
            .await,
        0
    );
    assert_eq!(
        conn.request("set_catalog_access", switch).await["result"],
        "applied"
    );

    // The app stopped between a notice and the record that it was handled.
    let notice = json!({"user":world.owner,"kind":"credit_low","severity":"info",
        "reference":"b_1:notice:1"});
    for _ in 0..2 {
        assert_eq!(
            conn.request("add_notice", notice.clone()).await["result"],
            "applied"
        );
        world.sql("DELETE FROM billing_applied").await;
    }
    let own = world.app.store.for_user(&world.owner).await.unwrap();
    let notices = own.notices().await.unwrap();
    assert_eq!(notices["notices"].as_array().unwrap().len(), 1);
    assert_eq!(notices["notices"][0]["kind"], "billing_credit_low");
    world.stop().await;
}

/// The message an ended connection is still working on is finished before the next greeting, so
/// it cannot write over what the new connection says.
#[tokio::test]
async fn an_old_message_ends_before_the_next_greeting() {
    let (mut world, billing, mut conn) = World::connected("charging").await;
    let gate = world.app.gate.lock().await;
    let grant = json!({"v":2,"id":"slow","type":"grant_tier","user":world.owner,"tier":"plus",
        "until":NOW+86_400,"reference":"b_1:grant:1"});
    conn.send(&grant).await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    drop(conn);
    assert!(!billing.connects_within(Duration::from_millis(200)).await);
    drop(gate);
    let (mut conn, hello) = world.greet(&billing, "charging").await;
    assert_eq!(hello["newest_change"], 1);
    let change = conn.expect("owner_tier").await;
    assert_eq!(
        (&change["tier"], &change["source"]),
        (&json!("plus"), &json!("paid"))
    );
    world.stop().await;
}

/// People who ask cannot take the places the connection itself needs, and slow links of many
/// people delay neither billing's messages nor a tier change.
#[tokio::test]
async fn slow_links_and_prices_delay_nothing_else() {
    let (mut world, _billing, mut conn) = World::connected("charging").await;
    let token = sign_in_as(&world.app, &world.owner).await;
    let ask = |method: &'static str, uri: &'static str, body: Value| {
        let (app, token) = (world.app.clone(), token.clone());
        tokio::spawn(async move { call(&app, method, uri, &token, body).await })
    };
    let links: Vec<_> = (0..50)
        .map(|_| ask("POST", LINK, json!({"details":true})))
        .collect();
    let mut open = Vec::new();
    for _ in 0..16 {
        open.push(conn.expect("billing_details_link").await);
    }
    // More than the app has places for: 32 in all, 12 of them for prices.
    let prices: Vec<_> = (0..40).map(|_| ask("GET", RATES, Value::Null)).collect();
    let asked = conn.expect("get_rates").await;
    let switch = json!({"user":world.owner,"allowed":true,"reason":"none"});
    assert_eq!(
        conn.request("set_catalog_access", switch).await["result"],
        "applied"
    );
    let read = json!({"after":0,"after_call_id":null});
    assert_eq!(conn.request("read_usage", read).await["ok"], true);
    world.insert_change(9, &world.gift).await;
    let change = conn.expect("owner_tier").await;
    conn.reply(&change, json!({"ok":true})).await;
    // One question for everybody, and no seventeenth link.
    while links.iter().filter(|link| link.is_finished()).count() < 34 {
        conn.quiet(Duration::from_millis(20)).await;
    }
    conn.quiet(Duration::from_millis(200)).await;
    let rates = json!({"ok":true,"prices_revision":4,"rates":[],"more":false});
    conn.reply(&asked, rates).await;
    for link in &open {
        let url = "https://pay.example.test/details/1";
        conn.reply(link, json!({"ok":true,"url":url,"expires_at":NOW+300}))
            .await;
    }
    let mut statuses = std::collections::BTreeMap::new();
    for link in links {
        *statuses.entry(link.await.unwrap().0.as_u16()).or_insert(0) += 1;
    }
    assert_eq!(
        statuses.into_iter().collect::<Vec<_>>(),
        [(200, 16), (503, 34)]
    );
    for page in prices {
        assert_eq!(page.await.unwrap(), (StatusCode::OK, json!({"rates":[]})));
    }
    conn.quiet(Duration::from_millis(80)).await;

    // Somebody leaves while their request is on its way: the next line is whole, the answer goes
    // nowhere, and the connection stays.
    let left = ask("POST", LINK, json!({"offer":"credit_5"}));
    let request = conn.expect("payment_link").await;
    left.abort();
    conn.reply(&request, json!({"ok":false,"error":"link_refused"}))
        .await;
    let next = ask("POST", LINK, json!({"offer":"credit_5"}));
    let request = conn.expect("payment_link").await;
    conn.reply(&request, json!({"ok":false,"error":"unavailable"}))
        .await;
    assert_eq!(next.await.unwrap().0, StatusCode::SERVICE_UNAVAILABLE);
    world.stop().await;
}

/// Billing says that it did something, but not what: only a new greeting tells whether it charges.
#[tokio::test]
async fn an_unusable_answer_to_the_start_greets_again() {
    let mut world = World::still().await;
    // So that only the answer can end the connection.
    let start = Duration::from_secs(3_600);
    world.hub.set_pace(Pace { start, ..fast() });
    let billing = Pretend::bind(&world.socket());
    world.start();
    let mut conn = world.connect(&billing, "waiting").await;
    let wire = world.hub.wire().expect("a connection");
    let asked = tokio::spawn(async move {
        let fields = json!({"by":"u_admin","prices_revision":4,"open_models":[]});
        wire.request(Group::Pages, "start_charging", fields).await
    });
    let request = conn.expect("start_charging").await;
    conn.reply(&request, json!({"ok":true,"result":"applied","state":"on"}))
        .await;
    let answer = soon("the result", asked).await.unwrap();
    assert_eq!(answer.unwrap_err(), Unanswered::Unknown);
    conn.closed().await;
    let _conn = world.connect(&billing, "charging").await;
    world
        .until("SELECT state='charging' FROM billing_link", 1)
        .await;
    world.stop().await;
}

/// A billing program that asks and never reads cannot fill the app's memory.
#[tokio::test]
async fn unread_answers_end_the_connection() {
    let mut world = World::still().await;
    world.change(|settings| settings.request_timeout_seconds = 1);
    let billing = Pretend::bind(&world.socket());
    world.start();
    let mut conn = world.connect(&billing, "charging").await;
    const MOST: usize = 50_000;
    assert!(conn.flood(MOST).await < MOST, "every answer was kept");
    drop(conn);
    let mut conn = world.connect(&billing, "charging").await;
    let read = json!({"after":0,"after_call_id":null});
    assert_eq!(conn.request("read_usage", read).await["ok"], true);
    world.stop().await;
}

/// The prices people see are billing's, only for models they can choose, from one price list.
#[tokio::test]
async fn prices_are_shown_for_published_models_only() {
    let (mut world, _billing, mut conn) = World::connected("charging").await;
    let agent = world.agent().await;
    crate::runtime_tests::catalog_calls_tests::catalog_models(&world.app, &world.owner, &agent)
        .await;
    let token = sign_in_as(&world.app, &world.owner).await;
    let rate = |entry: &str, input: i64| {
        json!({"entry_id":entry,"model":format!("{entry}-model"),"input":input,
            "cached_input":1,"cache_write":2,"output":3,"long_context":null})
    };
    let app = world.app.clone();
    let asked = tokio::spawn(async move { call(&app, "GET", RATES, &token, Value::Null).await });
    // Prices are saved between the first two pages, so the first is read again.
    for (after, revision, rates, more) in [
        (Value::Null, 4, vec![rate("cloud", 10)], true),
        (json!("cloud"), 5, vec![rate("removed", 30)], false),
        (Value::Null, 5, vec![rate("cloud", 20)], true),
        (json!("cloud"), 5, vec![rate("removed", 30)], false),
    ] {
        let page = conn.expect("get_rates").await;
        let from = &page["after"];
        assert_eq!(
            if from.is_null() {
                from
            } else {
                &from["entry_id"]
            },
            &after
        );
        let answer = json!({"ok":true,"prices_revision":revision,"rates":rates,"more":more});
        conn.reply(&page, answer).await;
    }
    let shown = asked.await.unwrap();
    assert_eq!(
        shown,
        (StatusCode::OK, json!({"rates":[rate("cloud", 20)]}))
    );
    world.stop().await;
}

/// What the owner's page shows, who may ask, and that a request without an answer is sent once.
#[tokio::test]
async fn people_see_their_own_offers_and_an_unknown_result() {
    let (mut world, billing, mut conn) = World::connected("charging").await;
    world.change(|settings| settings.request_timeout_seconds = 1);
    conn.closed().await;
    let mut conn = {
        drop(conn);
        world.connect(&billing, "charging").await
    };
    let offers = json!([{"code":"credit_5","kind":"credit","label":"$5 credit","renews":false}]);
    let sale = json!({"test_mode":true,"offers":offers,"buyers":[world.owner]});
    assert_eq!(conn.request("offers", sale).await["result"], "applied");
    let mut summary = json!({"user":world.owner,"as_of":NOW,"source":"paid","allowance_cents":1500,
        "allowance_used_cents":421,"credit_cents":500,"owed_cents":0,"ready_cents":12,
        "period_ends":NOW+9,"renewal":"renews","renewal_at":NOW+9,"purchases_blocked":false});
    let sent = summary.clone();
    // A summary kept from before `ready_cents` is read without it, and billing's next one replaces it.
    let own = world.app.store.for_user(&world.owner).await.unwrap();
    let old = summary.as_object_mut().unwrap();
    old.remove("user");
    old.remove("ready_cents");
    own.put("billing_plan_summary", &summary).await.unwrap();
    let token = sign_in_as(&world.app, &world.owner).await;
    let (status, page) = call(&world.app, "GET", "/api/v3/billing", &token, Value::Null).await;
    assert_eq!((status, &page["summary"]), (StatusCode::OK, &summary));
    assert_eq!(
        conn.request("set_plan_summary", sent).await["result"],
        "applied"
    );
    let (owner, gift) = (
        sign_in_as(&world.app, &world.owner).await,
        sign_in_as(&world.app, &world.gift).await,
    );
    let (_, page) = call(&world.app, "GET", "/api/v3/billing", &owner, Value::Null).await;
    assert_eq!(
        (&page["offers"], &page["test_mode"]),
        (&offers, &json!(true))
    );
    assert_eq!(page["summary"]["credit_cents"], 500);
    assert_eq!(page["summary"]["ready_cents"], 12);
    let (_, page) = call(&world.app, "GET", "/api/v3/billing", &gift, Value::Null).await;
    assert_eq!(
        (&page["offers"], &page["summary"]),
        (&json!([]), &Value::Null)
    );
    assert_eq!(page["connected"], true);
    assert!(!page.to_string().contains(&world.owner));

    // Only these two forms leave the app, and never for somebody else.
    for body in [
        json!({"offer":"credit_5","user":world.gift}),
        json!({"details":true,"by":"admin"}),
        json!({"offer":"credit_5","details":true}),
        json!({"offer":"Not A Code"}),
        json!({}),
        json!([]),
    ] {
        let (status, answer) = call(&world.app, "POST", LINK, &owner, body).await;
        assert_eq!(
            (status, &answer["error"]),
            (StatusCode::BAD_REQUEST, &json!("bad_request"))
        );
    }
    conn.quiet(Duration::from_millis(50)).await;
    let (status, answer) = {
        let body = json!({"offer":"credit_5"});
        let asked = call(&world.app, "POST", LINK, &owner, body);
        let (answered, _) = tokio::join!(asked, conn.expect("payment_link"));
        answered
    };
    assert_eq!(
        (status, &answer["error"]),
        (StatusCode::GATEWAY_TIMEOUT, &json!("result_unknown"))
    );
    conn.quiet(Duration::from_millis(100)).await;

    // Nothing is for sale without a connection.
    drop((conn, billing));
    world
        .until("SELECT offers IS NULL FROM billing_link", 1)
        .await;
    let (_, page) = call(&world.app, "GET", "/api/v3/billing", &owner, Value::Null).await;
    assert_eq!(
        (&page["configured"], &page["connected"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(
        (&page["offers"], &page["summary"]["credit_cents"]),
        (&json!([]), &json!(500))
    );
    let (status, _) = call(&world.app, "POST", LINK, &owner, json!({"details":true})).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let (status, _) = call(&world.app, "GET", RATES, &owner, Value::Null).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    world.stop().await;
}

/// The program's log, kept in memory.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// No link, no administrator's reason and nothing billing wrote stands in the log.
#[tokio::test]
async fn the_log_holds_no_content() {
    // While only one subscriber exists, the first thread that reaches a log line decides for all
    // whether it is wanted, by its own subscriber. A test beside this one has none, and would
    // switch the line off here too. With a second one every line is asked of both.
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let log = Log::default();
    let writer = log.clone();
    let _logging = tracing::subscriber::set_default(
        tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(move || writer.clone())
            .finish(),
    );
    let (mut world, billing, mut conn) = World::connected("charging").await;
    let token = sign_in_as(&world.app, &world.owner).await;
    for reply in [
        json!({"ok":true,"url":"https://pay.example.test/marker-link","expires_at":NOW}),
        json!({"ok":true,"url":"http://pay.example.test/marker-link","expires_at":NOW}),
        json!({"ok":false,"error":"marker error in words"}),
        json!({"ok":false,"error":"bad_request","field":"marker-field"}),
    ] {
        let asked = call(&world.app, "POST", LINK, &token, json!({"details":true}));
        let answered = async {
            let request = conn.expect("billing_details_link").await;
            conn.reply(&request, reply).await;
        };
        tokio::join!(asked, answered);
    }
    let admin = sign_in_as(&world.app, "admin").await;
    let clear = format!("/api/v3/admin/billing/purchase-block/{}/clear", world.owner);
    for reply in [
        json!({"ok":true,"result":"applied"}),
        json!({"ok":false,"error":"bad_request","field":"marker-field"}),
        json!({"ok":false,"error":"marker error in words"}),
    ] {
        let reason = json!({"reason":"marker-reason"});
        let asked = call(&world.app, "POST", &clear, &admin, reason);
        let answered = async {
            let request = conn.expect("clear_purchase_block").await;
            assert_eq!(request["reason"], "marker-reason");
            conn.reply(&request, reply).await;
        };
        tokio::join!(asked, answered);
    }
    // Nor in what the app keeps for administrators.
    let kept = world.app.store.events("", 0).await.unwrap();
    assert!(!serde_json::to_string(&kept).unwrap().contains("marker"));
    let refused = conn
        .request("marker-type in words", json!({"text":"marker-text"}))
        .await;
    assert_eq!(refused["error"], "unknown_type");
    conn.raw(b"marker-line\n").await;
    conn.closed().await;
    // The next connection comes after the last one's end was logged.
    billing.accept().await;
    world.stop().await;
    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    // The log works, and says what happened by name.
    assert!(log.contains("not_json_object"), "{log}");
    assert!(log.contains("Refused by billing"), "{log}");
    assert!(
        log.contains("An administrator's change in billing"),
        "{log}"
    );
    assert!(!log.contains("marker"), "{log}");
}
