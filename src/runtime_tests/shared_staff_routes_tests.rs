//! Asking for staff, staff coming in and going, and the lists that find them, through the routes
//! (docs/shared-conversations.md). The administrator owns the chats and the agent; Sam and Eve are
//! Operators of it, Bob joined by a link.
use super::shared_choices_tests::{call, join, person, request, sign_in, waiting_run};
use super::shared_staff_tests::{operator, reviewable_chat, set_operator, AGENT};
use super::*;
use crate::api::shared_staff::{agent_asks, end_ran_out};
use crate::shared_chat::{resolve, AccessKind, SharedChatPolicy};
use crate::store::staff::{expired_line, own_name};
use webagent_chat::shared::NewLink;
use webagent_chat_host_storage::shared_chat::settings;
use webagent_chat_host_storage::SharedChatStore;
use webagent_notifications::{help_alerts, staff_chats};

/// Somebody signed in: their account and their cookie.
struct Who {
    id: String,
    cookie: String,
}
impl Who {
    async fn new(app: &App, id: String) -> Self {
        let cookie = sign_in(app, &id).await;
        Self { id, cookie }
    }
    async fn call(&self, app: &App, method: &str, url: &str, body: Value) -> (StatusCode, Value) {
        call(app, &self.cookie, method, url, body).await
    }
    async fn join(&self, app: &App, sid: &str) -> (StatusCode, Value) {
        self.call(app, "POST", &format!("{sid}/join"), json!({}))
            .await
    }
    async fn ask(&self, app: &App, sid: &str, body: Value) -> (StatusCode, Value) {
        let mut body = body;
        if body["client_request_id"].is_null() {
            body["client_request_id"] = json!(uuid());
        }
        // The limit of requests in a minute has tests of its own.
        let mut app = app.clone();
        app.login_attempts = webagent_accounts::LoginAttempts::default();
        self.call(&app, "POST", &format!("{sid}/help"), body).await
    }
    async fn close(&self, app: &App, sid: &str, request: &Value) -> (StatusCode, Value) {
        let body = json!({"request_id":request});
        self.call(app, "DELETE", &format!("{sid}/help"), body).await
    }
    async fn answer(&self, app: &App, sid: &str, id: &Value, allow: bool) -> (StatusCode, Value) {
        let body = json!({"request_id":id,"allow":allow});
        self.call(app, "POST", &format!("{sid}/help/answer"), body)
            .await
    }
    async fn sharing(&self, app: &App, sid: &str) -> Value {
        let url = format!("{sid}/sharing");
        let (status, answer) = self.call(app, "GET", &url, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        answer
    }
    /// The texts of the lines in the People panel.
    async fn panel(&self, app: &App, sid: &str) -> String {
        let url = format!("{sid}/people-messages");
        let (status, answer) = self.call(app, "GET", &url, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        answer.to_string()
    }
}

/// The administrator, an Operator and a person who can join chats, with asking for help allowed.
async fn people(app: &App) -> (Who, Who, Who) {
    allow_help(app, true).await;
    let admin = Who::new(app, "admin".into()).await;
    let sam = operator(app, "sam").await;
    let bob = person(app, "bob", true).await;
    (admin, Who::new(app, sam).await, Who::new(app, bob).await)
}
async fn allow_help(app: &App, help: bool) {
    let raw: Vec<u8> = sqlx::query_scalar("SELECT metadata FROM agents WHERE id=?")
        .bind(AGENT)
        .fetch_one(&app.store.agent_pool)
        .await
        .unwrap();
    let mut metadata = app.store.unseal(&raw).unwrap();
    metadata["shared_chat"] = json!(SharedChatPolicy {
        shareable: true,
        help
    });
    sqlx::query("UPDATE agents SET metadata=?,revision=revision+1 WHERE id=?")
        .bind(app.store.seal_agent(&metadata).unwrap())
        .bind(AGENT)
        .execute(&app.store.agent_pool)
        .await
        .unwrap();
}
async fn record(app: &App, sid: &str) -> Value {
    let key = format!("session:{sid}");
    app.store.get(&key).await.unwrap().unwrap()
}
/// Changes fields of the chat's record.
async fn set(app: &App, sid: &str, fields: Value) {
    let mut session = record(app, sid).await;
    for (name, value) in fields.as_object().unwrap() {
        session[name] = value.clone();
    }
    // Straight into the row: a save keeps some of these as they were.
    sqlx::query("UPDATE docs SET value=? WHERE key=?")
        .bind(app.store.encode_user_record(&session).unwrap())
        .bind(format!("session:{sid}"))
        .execute(&app.store.pool)
        .await
        .unwrap();
}
async fn private_chat(app: &App) -> String {
    let sid = reviewable_chat(app, "admin").await;
    set(app, &sid, json!({"conversation_privacy":"private"})).await;
    sid
}
/// How many lines of the chat say exactly `text`.
async fn lines(app: &App, sid: &str, text: &str) -> usize {
    let (messages, _) = app.store.chat_snapshot(sid).await.unwrap();
    messages.iter().filter(|m| m["content"] == text).count()
}
async fn alerts(app: &App) -> usize {
    help_alerts::for_agent(&app.store.app_pool, AGENT, 100)
        .await
        .unwrap()
        .len()
}
/// The chats `user` is listed in as staff.
async fn listed(app: &App, user: &str) -> Vec<String> {
    let chats = staff_chats::for_user(&app.store.app_pool, user).await;
    chats.unwrap().into_iter().map(|(sid, _, _)| sid).collect()
}
/// The rights `user` has in the chat now.
async fn kind(app: &App, sid: &str, user: &str) -> Option<AccessKind> {
    resolve(app, sid, user).await.ok().map(|access| access.kind)
}
/// The request's time ran out long ago.
async fn age(app: &App, sid: &str) {
    let key = format!("shared_help:{sid}");
    let mut request = app.store.get(&key).await.unwrap().unwrap();
    let past = crate::now() - u64::from(settings().help_open_days) * 86_400 - 1;
    for field in ["requested_at", "taken_at"] {
        if request[field].is_u64() {
            request[field] = json!(past);
        }
    }
    app.store.put(&key, &request).await.unwrap();
    set(app, sid, json!({"last_active_at":past})).await;
}

/// The mark, the line in the chat, the line in the panel and the place in the staff member's list
/// are there together or not at all, and a second time adds nothing.
#[tokio::test]
async fn joining_and_its_line_commit_together() {
    let (_root, app) = fixture().await;
    let (admin, sam, _) = people(&app).await;
    let sid = reviewable_chat(&app, "admin").await;
    let line = "sam from the team joined.";
    sqlx::raw_sql(
        "CREATE TRIGGER stop_half_way BEFORE INSERT ON people_messages
         BEGIN SELECT RAISE(ABORT,'stopped'); END",
    )
    .execute(&app.store.pool)
    .await
    .unwrap();
    assert!(sam.join(&app, &sid).await.0.is_server_error());
    assert!(record(&app, &sid).await["operator_joined"][&sam.id].is_null());
    assert_eq!(lines(&app, &sid, line).await, 0);
    app.store.relay_notifications().await.unwrap();
    assert!(listed(&app, &sam.id).await.is_empty());
    assert_eq!(kind(&app, &sid, &sam.id).await, None);
    sqlx::raw_sql("DROP TRIGGER stop_half_way")
        .execute(&app.store.pool)
        .await
        .unwrap();

    for already in [false, true] {
        assert_eq!(
            sam.join(&app, &sid).await,
            (StatusCode::OK, json!({"joined":true,"already":already}))
        );
        assert_eq!(lines(&app, &sid, line).await, 1);
    }
    assert!(admin.panel(&app, &sid).await.contains(line));
    assert_eq!(kind(&app, &sid, &sam.id).await, Some(AccessKind::Staff));
    assert_eq!(listed(&app, &sam.id).await, [sid.as_str()]);
    let (_, chats) = request(&app, &sam.cookie, "GET", "sessions", Value::Null).await;
    assert!(chats.to_string().contains(&sid), "{chats}");

    // The reader's own row says what they are in the chat.
    for (who, role) in [(&sam, "staff"), (&admin, "owner")] {
        let sharing = who.sharing(&app, &sid).await;
        let own = sharing["participants"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["you"] == true);
        assert_eq!(own.unwrap()["role"], role, "{sharing}");
    }

    let leave = format!("{sid}/people/{}", sam.id);
    let (status, _) = sam.call(&app, "DELETE", &leave, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(lines(&app, &sid, "sam from the team left.").await, 1);
    assert_eq!(kind(&app, &sid, &sam.id).await, None);
    assert!(listed(&app, &sam.id).await.is_empty());
    // Whoever leaves by themselves may come back, with a line of its own.
    assert_eq!(sam.join(&app, &sid).await.0, StatusCode::OK);
    assert_eq!(lines(&app, &sid, line).await, 2);
}

/// What a closed website chat asks: that something happened, to each reader what they may know,
/// and never a name or a text.
#[tokio::test]
async fn the_closed_chat_learns_that_something_happened_and_not_what() {
    let (_root, app) = fixture().await;
    let (admin, sam, bob) = people(&app).await;
    let sid = private_chat(&app).await;
    let news = |who: &Who| {
        let (app, sid, cookie) = (app.clone(), sid.clone(), who.cookie.clone());
        async move {
            let url = format!("{sid}?view=news");
            let (status, answer) = call(&app, &cookie, "GET", &url, Value::Null).await;
            assert_eq!(status, StatusCode::OK, "{answer}");
            let said = answer["news"].to_string();
            assert!(!said.contains("sam") && !said.contains("blue"), "{said}");
            assert_eq!(answer["working"], false);
            answer["news"].clone()
        }
    };
    let quiet = json!({"open":false,"help":null,"staff":0,"wrote":null});
    assert_eq!(news(&admin).await, quiet);
    // What the agent asks of the owner is no request yet.
    let asked = agent_asks(&app, &sid, "admin", "call", "run", "a refund").await;
    assert_eq!(asked.unwrap()["status"], "asking");
    assert_eq!(news(&admin).await, quiet);
    let help = admin.sharing(&app, &sid).await["help"]["id"].clone();
    let (status, _) = admin.answer(&app, &sid, &help, true).await;
    assert_eq!(status, StatusCode::OK);
    let waits = json!({"open":true,"help":help,"staff":0,"wrote":null});
    assert_eq!(news(&admin).await, waits);

    assert_eq!(sam.join(&app, &sid).await.0, StatusCode::OK);
    let came = news(&admin).await;
    assert_eq!((&came["staff"], &came["wrote"]), (&json!(1), &Value::Null));
    // Staff do not count themselves.
    assert_eq!(news(&sam).await["staff"], 0);
    let says = |text: &'static str| json!({"client_message_id":uuid(),"text":text});
    let messages = format!("{sid}/people-messages");
    let (status, row) = sam
        .call(&app, "POST", &messages, says("The blue one"))
        .await;
    assert_eq!(status, StatusCode::OK, "{row}");
    let wrote = json!({"seq":row["seq"],"staff":true});
    assert_eq!(news(&admin).await["wrote"], wrote);
    assert!(news(&sam).await["wrote"].is_null(), "their own message");
    let read = format!("{messages}/read");
    let (status, _) = admin
        .call(&app, "POST", &read, json!({"seq":row["seq"]}))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(news(&admin).await["wrote"].is_null(), "read already");

    // A request that ran out counts as ended, and asking changes nothing.
    age(&app, &sid).await;
    assert!(news(&admin).await["help"].is_null());
    let stored = app.store.get(&format!("shared_help:{sid}")).await.unwrap();
    assert_eq!(stored.unwrap()["status"], "taken");
    end_ran_out(&app, "admin", &sid, help.as_str().unwrap())
        .await
        .unwrap();
    let ended = news(&admin).await;
    assert_eq!(
        (&ended["open"], &ended["staff"]),
        (&json!(false), &json!(0))
    );

    join(&app, &sid, &bob.id).await;
    let (status, row) = bob.call(&app, "POST", &messages, says("A blue one?")).await;
    assert_eq!(status, StatusCode::OK, "{row}");
    let joined = news(&admin).await;
    let wrote = json!({"seq":row["seq"],"staff":false});
    assert_eq!((&joined["open"], &joined["wrote"]), (&json!(true), &wrote));
    assert_eq!(news(&bob).await["open"], true);
}

/// While the agent waits, the row has the flag of the run before: the closed chat is told that the
/// agent is still at work, so it does not take that flag for news.
#[tokio::test]
async fn the_closed_chat_counts_a_waiting_run_as_work() {
    let (_root, app) = fixture().await;
    let admin = Who::new(&app, "admin".into()).await;
    let sid = conversation(&app).await;
    let first = queued(&app, &sid).await;
    let run = waiting_run(&app, &first, "admin").await;
    let key = format!("run:{first}");
    let mut before = app.store.get(&key).await.unwrap().unwrap();
    before["status"] = json!("completed");
    app.store.put(&key, &before).await.unwrap();
    set(&app, &sid, json!({"flag":"complete","flag_set_at":7})).await;
    let key = format!("run:{run}");
    for (status, working) in [
        ("waiting_approval", true),
        ("waiting_gate", true),
        ("recovery", true),
        ("completed", false),
    ] {
        let mut waiting = app.store.get(&key).await.unwrap().unwrap();
        waiting["status"] = json!(status);
        app.store.put(&key, &waiting).await.unwrap();
        let url = format!("{sid}?view=news");
        let (code, answer) = admin.call(&app, "GET", &url, Value::Null).await;
        assert_eq!(code, StatusCode::OK, "{answer}");
        assert_eq!(answer["working"], working, "{status}: {answer}");
    }
}

#[tokio::test]
async fn two_staff_come_in_at_once_and_one_takes_the_request() {
    let (_root, app) = fixture().await;
    let (admin, sam, _) = people(&app).await;
    let eve = operator(&app, "eve").await;
    let eve = Who::new(&app, eve).await;
    let sid = reviewable_chat(&app, "admin").await;
    let (status, asked) = admin.ask(&app, &sid, json!({})).await;
    assert_eq!(status, StatusCode::OK, "{asked}");
    assert_eq!(asked["help"]["status"], "pending");
    assert_eq!(alerts(&app).await, 1);
    let (one, two) = tokio::join!(sam.join(&app, &sid), eve.join(&app, &sid));
    assert_eq!((one.0, two.0), (StatusCode::OK, StatusCode::OK));
    let sharing = admin.sharing(&app, &sid).await;
    let help = &sharing["help"];
    assert_eq!(help["status"], "taken");
    let taker = &help["taken_by"];
    assert!(
        *taker == json!({"user_id":sam.id,"display_name":"sam"})
            || *taker == json!({"user_id":eve.id,"display_name":"eve"}),
        "{help}"
    );
    for (who, name) in [(&sam, "sam"), (&eve, "eve")] {
        assert_eq!(kind(&app, &sid, &who.id).await, Some(AccessKind::Staff));
        let line = format!("{name} from the team joined.");
        assert_eq!(lines(&app, &sid, &line).await, 1);
    }
    assert_eq!(alerts(&app).await, 0);
    // Only the last of them to go ends it.
    for (who, status) in [(&sam, "taken"), (&eve, "closed")] {
        let url = format!("{sid}/people/{}", who.id);
        let (left, _) = who.call(&app, "DELETE", &url, Value::Null).await;
        assert_eq!(left, StatusCode::OK);
        assert_eq!(admin.sharing(&app, &sid).await["help"]["status"], status);
    }
}

/// Neither somebody who joined, nor staff, nor the agent lets staff into a private chat.
#[tokio::test]
async fn only_the_owner_opens_a_private_chat() {
    let (_root, app) = fixture().await;
    let (admin, sam, bob) = people(&app).await;
    let sid = private_chat(&app).await;
    join(&app, &sid, &bob.id).await;
    for body in [json!({}), json!({"open":true})] {
        let (status, refused) = bob.ask(&app, &sid, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(refused["code"], "owner_only");
    }
    assert_eq!(sam.join(&app, &sid).await.0, StatusCode::NOT_FOUND);
    assert_eq!(sam.ask(&app, &sid, json!({"open":true})).await.0, 404);

    let asked = agent_asks(&app, &sid, &bob.id, "call-1", "run-1", "a refund")
        .await
        .unwrap();
    assert_eq!(
        asked,
        json!({"outcome":"waiting_for_user","status":"asking"})
    );
    assert_eq!(alerts(&app).await, 0);
    assert_eq!(sam.join(&app, &sid).await.0, StatusCode::NOT_FOUND);
    // Only the owner learns that the agent waits for their answer.
    let help = admin.sharing(&app, &sid).await["help"].clone();
    assert_eq!(help["status"], "asking");
    assert_eq!(help["reason"], "a refund");
    assert_eq!(
        bob.sharing(&app, &sid).await["help"],
        json!({"status":"none"})
    );
    let (status, refused) = bob.answer(&app, &sid, &help["id"], true).await;
    assert_eq!(
        (status, &refused["code"]),
        (StatusCode::FORBIDDEN, &json!("owner_only"))
    );
    let (status, refused) = bob.close(&app, &sid, &help["id"]).await;
    assert_eq!(
        (status, &refused["code"]),
        (StatusCode::CONFLICT, &json!("changed"))
    );

    let (status, answer) = admin.answer(&app, &sid, &help["id"], true).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["help"]["status"], "pending");
    assert_eq!(answer["help"]["opened_private"], true);
    assert_eq!(alerts(&app).await, 1);
    // Bob sees that staff were asked, not why.
    let seen = bob.sharing(&app, &sid).await["help"].clone();
    assert_eq!(seen["status"], "pending");
    assert!(seen["reason"].is_null());
    let (status, _) = admin.answer(&app, &sid, &help["id"], true).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(sam.join(&app, &sid).await.0, StatusCode::OK);
    // The agent asks again while somebody is there.
    let again = agent_asks(&app, &sid, &bob.id, "call-2", "run-2", "a refund")
        .await
        .unwrap();
    assert_eq!(again, json!({"outcome":"joined","status":"taken"}));
    // The agent that asked is told that somebody came.
    let notices = app.store.list(&format!("background_notice:{sid}:")).await;
    let notices = notices.unwrap();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert_eq!(notices[0]["asked_by_run"], "run-1");
    assert_eq!(notices[0]["status"], "resolved");
}

/// Closing takes staff out of a private chat with everything they had going, and it is private
/// again.
#[tokio::test]
async fn closing_takes_staff_out_of_a_private_chat() {
    let (_root, app) = fixture().await;
    let (admin, sam, _) = people(&app).await;
    let sid = private_chat(&app).await;
    let (status, refused) = admin.ask(&app, &sid, json!({})).await;
    assert_eq!(
        (status, &refused["code"]),
        (StatusCode::CONFLICT, &json!("needs_consent"))
    );
    let (status, asked) = admin.ask(&app, &sid, json!({"open":true})).await;
    assert_eq!(status, StatusCode::OK, "{asked}");
    let id = &asked["help"]["id"];
    assert_eq!(sam.join(&app, &sid).await.0, StatusCode::OK);
    let message = json!({"client_message_id":uuid(),"text":"hello"});
    let (status, sent) = sam
        .call(&app, "POST", &format!("{sid}/messages"), message)
        .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{sent}");

    // Sam had no name of his own when he came in.
    let mut people = record(&app, &sid).await["people"].clone();
    people["members"][&sam.id]["name"] = json!("Someone from the team");
    set(&app, &sid, json!({"people":people})).await;

    let (status, closed) = admin.close(&app, &sid, id).await;
    assert_eq!(status, StatusCode::OK, "{closed}");
    assert_eq!(closed["help"]["status"], "closed");
    assert_eq!(kind(&app, &sid, &sam.id).await, None);
    let (status, _) = sam.call(&app, "GET", &sid, Value::Null).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(record(&app, &sid).await["operator_joined"][&sam.id].is_null());
    assert!(listed(&app, &sam.id).await.is_empty());
    let run = app.run(sent["run_id"].as_str().unwrap()).await.unwrap();
    assert_eq!(run["status"], "cancelled");
    // What he wrote stays marked as staff's.
    let (_, page) = admin.call(&app, "GET", &sid, Value::Null).await;
    let rows = page["messages"].as_array().unwrap();
    let hello = rows.iter().find(|row| row["content"] == "hello");
    assert_eq!(hello.unwrap()["author_staff"], true, "{page}");
    let panel = admin.panel(&app, &sid).await;
    for line in ["sam from the team left.", "The help request was closed."] {
        assert_eq!(lines(&app, &sid, line).await, 1, "{line}");
        assert!(panel.contains(line), "{panel}");
    }
    assert_eq!(sam.join(&app, &sid).await.0, StatusCode::NOT_FOUND);
    let (status, again) = admin.close(&app, &sid, id).await;
    assert_eq!(
        (status, &again["code"]),
        (StatusCode::CONFLICT, &json!("changed"))
    );

    // In a chat staff may review they stay, and whoever took the request may close it too.
    let open = reviewable_chat(&app, "admin").await;
    let (_, asked) = admin.ask(&app, &open, json!({})).await;
    assert_eq!(sam.join(&app, &open).await.0, StatusCode::OK);
    assert_eq!(sam.sharing(&app, &open).await["staff"]["can_close"], true);
    let (status, _) = sam.close(&app, &open, &asked["help"]["id"]).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(kind(&app, &open, &sam.id).await, Some(AccessKind::Staff));
}

#[tokio::test]
async fn removed_staff_cannot_return_until_help_is_asked() {
    let (_root, app) = fixture().await;
    let (admin, sam, bob) = people(&app).await;
    let eve = operator(&app, "eve").await;
    let eve = Who::new(&app, eve).await;
    let sid = reviewable_chat(&app, "admin").await;
    join(&app, &sid, &bob.id).await;
    let (_, asked) = admin.ask(&app, &sid, json!({})).await;
    for who in [&sam, &eve] {
        assert_eq!(who.join(&app, &sid).await.0, StatusCode::OK);
    }
    // Taking out one of them takes out all, and ends the request.
    let url = format!("{sid}/people/{}", sam.id);
    let (status, _) = admin.call(&app, "DELETE", &url, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    for who in [&sam, &eve] {
        assert_eq!(kind(&app, &sid, &who.id).await, None);
        assert_eq!(who.join(&app, &sid).await.0, StatusCode::NOT_FOUND);
        let preview = format!("{sid}/join");
        let (status, _) = who.call(&app, "GET", &preview, Value::Null).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(listed(&app, &who.id).await.is_empty());
    }
    assert!(admin
        .panel(&app, &sid)
        .await
        .contains("removed the team from this chat."));
    let sharing = admin.sharing(&app, &sid).await;
    assert_eq!(sharing["help"]["id"], asked["help"]["id"]);
    assert_eq!(sharing["help"]["status"], "closed");
    assert_eq!(sharing["staff"]["closed"], true);
    assert_eq!(sharing["staff"]["may_join"], false);
    assert_eq!(
        kind(&app, &sid, &bob.id).await,
        Some(AccessKind::Participant)
    );

    // Neither the agent nor somebody who joined opens it again.
    let asked = agent_asks(&app, &sid, "admin", "call", "run", "help")
        .await
        .unwrap();
    assert_eq!(asked["outcome"], "waiting_for_user");
    let id = admin.sharing(&app, &sid).await["help"]["id"].clone();
    let (status, answer) = admin.answer(&app, &sid, &id, false).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["help"]["status"], "cancelled");
    assert_eq!(sam.join(&app, &sid).await.0, StatusCode::NOT_FOUND);
    let (status, refused) = bob.ask(&app, &sid, json!({})).await;
    assert_eq!(
        (status, &refused["code"]),
        (StatusCode::FORBIDDEN, &json!("owner_only"))
    );
    let (_, refused) = admin.ask(&app, &sid, json!({})).await;
    assert_eq!(refused["code"], "needs_consent");
    let (status, asked) = admin.ask(&app, &sid, json!({"open":true})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(asked["help"]["opened_private"], false);
    assert_eq!(sam.join(&app, &sid).await.0, StatusCode::OK);
}

/// Whoever may not join gets the answer of a chat that does not exist, whatever the reason.
#[tokio::test]
async fn join_answers_do_not_reveal_chats() {
    let (_root, app) = fixture().await;
    let (admin, sam, bob) = people(&app).await;
    let open = reviewable_chat(&app, "admin").await;
    let archived = reviewable_chat(&app, "admin").await;
    set(&app, &archived, json!({"status":"archived"})).await;
    let closed = reviewable_chat(&app, "admin").await;
    set(&app, &closed, json!({"staff_closed":true})).await;
    let hidden = reviewable_chat(&app, "admin").await;
    set(&app, &hidden, json!({"designer_hidden":true})).await;
    let private = private_chat(&app).await;
    let own = reviewable_chat(&app, &sam.id).await;
    let missing = uuid();
    for method in ["GET", "POST"] {
        let nothing = |who: &Who, sid: &str| {
            let (app, cookie) = (app.clone(), who.cookie.clone());
            let url = format!("{sid}/join");
            async move { call(&app, &cookie, method, &url, json!({})).await }
        };
        let expected = nothing(&sam, &missing).await;
        assert_eq!(expected.0, StatusCode::NOT_FOUND);
        for sid in [&archived, &closed, &hidden, &private, &own] {
            assert_eq!(nothing(&sam, sid).await, expected, "{method}");
        }
        // Neither the chat's owner nor somebody who is no staff.
        for who in [&admin, &bob] {
            assert_eq!(nothing(who, &open).await, expected, "{method}");
        }
    }
    // The list has one answer as well.
    let list = |agent: &str| format!("agents/{agent}/shared-sessions");
    let refused = request(&app, &bob.cookie, "GET", &list(AGENT), Value::Null).await;
    assert_eq!(refused.0, StatusCode::NOT_FOUND);
    for who in [&bob, &sam] {
        let missing = request(&app, &who.cookie, "GET", &list("missing"), Value::Null).await;
        assert_eq!(missing, refused);
    }
}

#[tokio::test]
async fn the_join_preview_changes_nothing() {
    let (_root, app) = fixture().await;
    let (admin, sam, _) = people(&app).await;
    let sid = reviewable_chat(&app, "admin").await;
    let (_, asked) = admin.ask(&app, &sid, json!({})).await;
    let help = &asked["help"];
    let before = record(&app, &sid).await;
    let snapshot = app.store.chat_snapshot(&sid).await.unwrap().0;
    let url = format!("{sid}/join");
    for _ in 0..2 {
        let (status, seen) = sam.call(&app, "GET", &url, Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{seen}");
        assert_eq!(seen["agent"]["id"], AGENT);
        assert_eq!(
            seen["person"],
            json!(own_name(&app.store, "admin").await.unwrap())
        );
        assert_eq!(
            seen["request"],
            json!({"id":help["id"],"status":"pending","requested_at":help["requested_at"]})
        );
        assert_eq!(
            (&seen["in_chat"], &seen["private"]),
            (&json!(false), &json!(false))
        );
        // Not even the title: it is made from what the person wrote.
        assert!(!seen.to_string().contains("zebrafish"), "{seen}");
    }
    assert_eq!(record(&app, &sid).await, before);
    assert_eq!(app.store.chat_snapshot(&sid).await.unwrap().0, snapshot);
    assert_eq!(kind(&app, &sid, &sam.id).await, None);
    assert_eq!(alerts(&app).await, 1);
    assert_eq!(sam.join(&app, &sid).await.0, StatusCode::OK);
    let (_, seen) = sam.call(&app, "GET", &url, Value::Null).await;
    assert_eq!(seen["in_chat"], true);
    assert_eq!(seen["request"]["status"], "taken");
}

/// Newest first, page by page, however many chats of other agents there are, without the chats
/// staff may not join and without a title.
#[tokio::test]
async fn the_list_pages_by_agent() {
    let (_root, app) = fixture().await;
    let (admin, sam, _) = people(&app).await;
    let mut chats = Vec::new();
    for _ in 0..4 {
        let sid = reviewable_chat(&app, "admin").await;
        queued(&app, &sid).await;
        chats.push(sid);
    }
    let waiting = chats.pop().unwrap();
    assert_eq!(admin.ask(&app, &waiting, json!({})).await.0, StatusCode::OK);
    for fields in [
        json!({"conversation_privacy":"private"}),
        json!({"staff_closed":true}),
        json!({"status":"archived"}),
        json!({"designer_hidden":true}),
        json!({"module_silent":true}),
    ] {
        let sid = reviewable_chat(&app, "admin").await;
        queued(&app, &sid).await;
        set(&app, &sid, fields).await;
    }
    // Their own chat, and one nobody wrote in.
    let own = reviewable_chat(&app, &sam.id).await;
    let hello = json!({"client_message_id":uuid(),"text":"hello"});
    let (status, _) = sam
        .call(&app, "POST", &format!("{own}/messages"), hello)
        .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    reviewable_chat(&app, "admin").await;
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<1100) \
         INSERT INTO shared_sessions(session_id,owner_id,agent_id) \
         SELECT 'other-'||i,'admin','another-agent' FROM n",
    )
    .execute(&app.store.app_pool)
    .await
    .unwrap();

    let page = |query: String| {
        let (app, cookie) = (app.clone(), sam.cookie.clone());
        async move {
            let url = format!("agents/{AGENT}/shared-sessions?limit=2{query}");
            request(&app, &cookie, "GET", &url, Value::Null).await
        }
    };
    let ids = |rows: &Value| -> Vec<String> {
        let rows = rows.as_array().unwrap().iter();
        rows.map(|row| row["session_id"].as_str().unwrap().to_owned())
            .collect()
    };
    let (mut seen, mut before, mut pages) = (Vec::new(), String::new(), 0);
    loop {
        let (status, answer) = page(before.clone()).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        assert!(!answer.to_string().contains("zebrafish"), "{answer}");
        let first = if pages == 0 {
            vec![waiting.clone()]
        } else {
            vec![]
        };
        assert_eq!(ids(&answer["requests"]), first);
        for row in answer["requests"].as_array().unwrap() {
            assert_eq!(row["request"]["status"], "pending");
        }
        for row in answer["chats"].as_array().unwrap() {
            assert_eq!(row["in_chat"], false);
            assert!(row["request"].is_null());
            assert!(row["started_at"].is_u64() && row["last_active_at"].is_u64());
        }
        seen.extend(ids(&answer["chats"]));
        pages += 1;
        assert!(pages < 10, "{answer}");
        match answer["next"].as_str() {
            Some(next) => before = format!("&before={next}"),
            None => break,
        }
    }
    chats.reverse();
    assert_eq!(seen, chats);
    for bad in ["&before=soon", "&before=-1"] {
        assert_eq!(page(bad.into()).await.0, StatusCode::BAD_REQUEST);
    }
}

/// Every refusal has a code the page answers by.
#[tokio::test]
async fn help_refusals_carry_their_code() {
    let (_root, app) = fixture().await;
    allow_help(&app, true).await;
    let admin = Who::new(&app, "admin".into()).await;
    let bob = person(&app, "bob", true).await;
    let bob = Who::new(&app, bob).await;
    let sid = reviewable_chat(&app, "admin").await;
    join(&app, &sid, &bob.id).await;
    let code = |answer: (StatusCode, Value)| {
        assert!(answer.1["error"].is_string(), "{}", answer.1);
        let code = answer.1["code"].as_str().unwrap_or_default().to_owned();
        (answer.0.as_u16(), code)
    };
    // The administrator, who owns the agent and the chat, is its only staff.
    let refused = admin.ask(&app, &sid, json!({})).await;
    assert_eq!(code(refused), (409, "no_staff".into()));
    let staff = admin.sharing(&app, &sid).await["staff"].clone();
    assert_eq!(
        (&staff["available"], &staff["can_ask"], &staff["may_open"]),
        (&json!(false), &json!(false), &json!(false))
    );

    let sam = operator(&app, "sam").await;
    let sam = Who::new(&app, sam).await;
    assert_eq!(
        admin.sharing(&app, &sid).await["staff"],
        json!({"available":true,"may_join":true,"closed":false,"private":false,"can_ask":true,
            "may_open":true,"can_close":false,"open_days":settings().help_open_days})
    );
    allow_help(&app, false).await;
    let refused = admin.ask(&app, &sid, json!({})).await;
    assert_eq!(code(refused), (409, "help_off".into()));
    assert_eq!(admin.sharing(&app, &sid).await["staff"]["can_ask"], false);
    allow_help(&app, true).await;

    // Somebody who joined asks, the same call twice, and cancels what they asked for themselves.
    let body = json!({"client_request_id":"once"});
    let first = bob.ask(&app, &sid, body.clone()).await;
    assert_eq!(first.0, StatusCode::OK, "{}", first.1);
    assert_eq!(bob.ask(&app, &sid, body).await, first);
    let id = &first.1["help"]["id"];
    assert_eq!(admin.ask(&app, &sid, json!({})).await.1["help"]["id"], *id);
    let (status, cancelled) = bob.close(&app, &sid, id).await;
    assert_eq!(status, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["help"]["status"], "cancelled");
    assert_eq!(alerts(&app).await, 0);
    let refused = bob.close(&app, &sid, id).await;
    assert_eq!(code(refused), (409, "changed".into()));
    let refused = admin.answer(&app, &sid, id, true).await;
    assert_eq!(code(refused), (409, "changed".into()));

    // The owner's request is not Bob's to end, and staff ask nobody.
    let (_, asked) = admin.ask(&app, &sid, json!({})).await;
    let id = &asked["help"]["id"];
    let refused = bob.close(&app, &sid, id).await;
    assert_eq!(code(refused), (403, "owner_only".into()));
    assert_eq!(sam.join(&app, &sid).await.0, StatusCode::OK);
    let refused = sam.ask(&app, &sid, json!({})).await;
    assert_eq!(code(refused), (403, "owner_only".into()));
    assert_eq!(admin.close(&app, &sid, id).await.0, StatusCode::OK);

    for _ in 2..settings().help_requests_per_chat_per_day {
        let (status, asked) = admin.ask(&app, &sid, json!({})).await;
        assert_eq!(status, StatusCode::OK, "{asked}");
        let (status, _) = admin.close(&app, &sid, &asked["help"]["id"]).await;
        assert_eq!(status, StatusCode::OK);
    }
    let refused = admin.ask(&app, &sid, json!({})).await;
    assert_eq!(code(refused), (429, "too_many_help_requests".into()));
    let asked = agent_asks(&app, &sid, "admin", "call", "run", "help").await;
    assert_eq!(asked.unwrap(), json!({"outcome":"too_many","status":null}));
}

/// A request ends once by itself: by the hourly pass while it waits, and when the chat is next read
/// once it was taken or its staff are staff no more.
#[tokio::test]
async fn a_request_ends_by_itself_once() {
    let (_root, app) = fixture().await;
    let (admin, sam, _) = people(&app).await;
    let sid = reviewable_chat(&app, "admin").await;
    let (_, asked) = admin.ask(&app, &sid, json!({})).await;
    let id = asked["help"]["id"].as_str().unwrap();
    // Not yet.
    end_ran_out(&app, "admin", &sid, id).await.unwrap();
    assert_eq!(alerts(&app).await, 1);
    age(&app, &sid).await;
    for _ in 0..2 {
        end_ran_out(&app, "admin", &sid, id).await.unwrap();
    }
    assert_eq!(alerts(&app).await, 0);
    let line = expired_line(settings().help_open_days);
    assert_eq!(lines(&app, &sid, &line).await, 1);
    let sharing = admin.sharing(&app, &sid).await;
    assert_eq!(sharing["help"]["status"], "expired");

    let sid = private_chat(&app).await;
    admin.ask(&app, &sid, json!({"open":true})).await;
    assert_eq!(sam.join(&app, &sid).await.0, StatusCode::OK);
    age(&app, &sid).await;
    // Refused before anything ended it, and ended by the next look at the chat.
    assert_eq!(kind(&app, &sid, &sam.id).await, None);
    let sharing = admin.sharing(&app, &sid).await;
    assert_eq!(sharing["help"]["status"], "closed");
    assert!(record(&app, &sid).await["operator_joined"][&sam.id].is_null());
    assert!(listed(&app, &sam.id).await.is_empty());

    let sid = reviewable_chat(&app, "admin").await;
    admin.ask(&app, &sid, json!({})).await;
    assert_eq!(sam.join(&app, &sid).await.0, StatusCode::OK);
    set_operator(&app, &sam.id, false).await;
    let sharing = admin.sharing(&app, &sid).await;
    assert_eq!(sharing["help"]["status"], "closed");
    assert_eq!(sharing["participants"].as_array().unwrap().len(), 1);
    assert!(listed(&app, &sam.id).await.is_empty());
}

/// Staff who open a link come in as staff and leave its place; a mark that lets nobody in any
/// more does not stand in the way of the link.
#[tokio::test]
async fn a_link_lets_staff_in_as_staff_or_like_anybody_else() {
    let (_root, app) = fixture().await;
    let (_, sam, bob) = people(&app).await;
    let link = |sid: &str| {
        let (store, sid) = (app.store.clone(), sid.to_owned());
        async move {
            let name = uuid();
            let one = NewLink::one_person(&name, 3600);
            let issued = store.shared_invite_issue(&sid, "admin", &one).await;
            issued.unwrap()["token"].clone()
        }
    };
    let redeem = |who: &Who, token: Value| {
        let (app, cookie) = (app.clone(), who.cookie.clone());
        async move {
            let body = json!({"token":token,"client_request_id":"redeem"});
            let url = "chat-invitations/redeem";
            request(&app, &cookie, "POST", url, body).await.0
        }
    };
    let sid = reviewable_chat(&app, "admin").await;
    let token = link(&sid).await;
    assert_eq!(redeem(&sam, token.clone()).await, StatusCode::OK);
    assert_eq!(kind(&app, &sid, &sam.id).await, Some(AccessKind::Staff));
    assert!(!app
        .store
        .shared_is_participant(&sid, &sam.id)
        .await
        .unwrap());
    assert_eq!(redeem(&bob, token).await, StatusCode::OK);
    assert_eq!(
        kind(&app, &sid, &bob.id).await,
        Some(AccessKind::Participant)
    );

    // The chat is not open to staff any more, or Sam is none: the mark is worth nothing.
    set(&app, &sid, json!({"conversation_privacy":"private"})).await;
    let former = reviewable_chat(&app, "admin").await;
    assert_eq!(sam.join(&app, &former).await.0, StatusCode::OK);
    for (sid, still) in [(&sid, true), (&former, false)] {
        set_operator(&app, &sam.id, still).await;
        assert_eq!(kind(&app, sid, &sam.id).await, None);
        assert_eq!(redeem(&sam, link(sid).await).await, StatusCode::OK);
        assert_eq!(
            kind(&app, sid, &sam.id).await,
            Some(AccessKind::Participant)
        );
        assert!(record(&app, sid).await["operator_joined"][&sam.id].is_null());
    }
}
