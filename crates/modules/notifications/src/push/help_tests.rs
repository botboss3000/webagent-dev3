// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use crate::outbox::{self, Plane};
use crate::staging::Notice;
use crate::Source;
use sqlx::SqlitePool;

const ANA: Source<'static> = Source {
    user_id: "ana",
    agent_id: "helper",
};

/// The databases of the chat's owner `ana` and of the app, with a device of each of `people`.
async fn planes(people: &[&str]) -> (tempfile::TempDir, SqlitePool, SqlitePool) {
    let root = tempfile::tempdir().unwrap();
    let open = |name: &str, user| {
        let path = root.path().join(name);
        async move {
            webagent_storage::pool::open_pool(&path, true, user)
                .await
                .unwrap()
        }
    };
    let (app, ana) = (open("app.db", false).await, open("ana.db", true).await);
    outbox::schema(&app, Plane::Application).await.unwrap();
    outbox::schema(&ana, Plane::User).await.unwrap();
    sqlx::query("INSERT INTO docs(key,value) VALUES('session:s',?)")
        .bind(br#"{"id":"s","agent_id":"helper"}"#.to_vec())
        .execute(&ana)
        .await
        .unwrap();
    for person in people {
        sqlx::query(
            "INSERT INTO push_device(id,user_id,service,address_digest,sealed,key_id,proof,\
             status,generation,auth_key,auth_expires,created_at,opened_at) \
             VALUES('d-'||?,?,'google',?,x'00','k','p','on','g','auth:x',0,0,0)",
        )
        .bind(person)
        .bind(person)
        .bind(person)
        .execute(&app)
        .await
        .unwrap();
    }
    (root, app, ana)
}

fn request(id: &str, at: i64) -> Request<'_> {
    Request {
        session_id: "s",
        agent_id: "helper",
        owner_id: "ana",
        request_id: id,
        requested_at: at,
        expires_at: at + 7 * 86_400,
    }
}

fn names(people: &[&str]) -> Vec<String> {
    people.iter().map(|&person| person.to_owned()).collect()
}

async fn ask(ana: &SqlitePool, id: &str, at: i64, people: &[&str]) {
    let mut tx = ana.begin().await.unwrap();
    stage(&mut tx, &request(id, at), &names(people))
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

/// The event a request's end stages, in the chat owner's transaction.
async fn end(ana: &SqlitePool, id: &str, kind: &str, status: &str) {
    let mut tx = ana.begin().await.unwrap();
    let notice = Notice {
        event_key: &end_key(id, status),
        kind,
        session_id: "s",
        run_id: None,
        status: Some(status),
    };
    outbox::stage(&mut tx, &ANA, &notice, |raw| {
        Ok(serde_json::from_slice(raw)?)
    })
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

async fn relay_all(app: &SqlitePool, ana: &SqlitePool) {
    while outbox::relay(app, ana, "ana").await.unwrap() > 0 {}
}

/// `person request` of every alert.
async fn alerts(app: &SqlitePool) -> Vec<String> {
    sqlx::query_scalar("SELECT user_id||' '||request_id FROM help_alerts ORDER BY user_id")
        .fetch_all(app)
        .await
        .unwrap()
}

/// `person state` of every job.
async fn queued(app: &SqlitePool) -> Vec<String> {
    sqlx::query_scalar("SELECT person||' '||state FROM push_job ORDER BY event_id")
        .fetch_all(app)
        .await
        .unwrap()
}

fn today() -> i64 {
    i64::try_from(crate::now()).unwrap()
}

#[test]
fn event_ids_name_their_request() {
    let prefix = event_prefix("ana", "h1");
    assert_eq!(prefix, "ana:help:h1:push:");
    assert_eq!(request_of("ana", &format!("{prefix}ask:sam")), Some("h1"));
    let taken = event_id("ana", &end_key("h1", "taken"));
    assert_eq!(request_of("ana", &taken), Some("h1"));
    assert_eq!(request_of("eve", &taken), None);
    assert_eq!(request_of("ana", "ana:run:r:push:x"), None);
    assert!(is_reminder("ana", &format!("{prefix}remind:sam")));
    assert!(!is_reminder("ana", &format!("{prefix}ask:remind:")));
    assert_eq!(ended("ana", "session.help_taken", &taken), Some("h1"));
    assert_eq!(ended("ana", "session.help_requested", &taken), None);
}

#[tokio::test]
async fn help_alerts_carry_no_chat_text() {
    let (_root, app, ana) = planes(&["sam"]).await;
    let at = today();
    ask(&ana, "h1", at, &["sam"]).await;
    let payload: String = sqlx::query_scalar("SELECT payload FROM notification_stage")
        .fetch_one(&ana)
        .await
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&payload).unwrap(),
        json!({"v":1,"person":"sam","request":"h1","requested_at":at,"expires_at":at + 7 * 86_400})
    );
    relay_all(&app, &ana).await;
    let job: (String, String, String, i64, i64) =
        sqlx::query_as("SELECT kind,place,owner_user,urgent,expires_at FROM push_job")
            .fetch_one(&app)
            .await
            .unwrap();
    let place = "needs:s".to_owned();
    let expires = at + 7 * 86_400;
    assert_eq!(job, ("push.help".into(), place, "ana".into(), 1, expires));
    let events: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM notification_outbox")
        .fetch_one(&app)
        .await
        .unwrap();
    assert_eq!(events, 0);
}

#[tokio::test]
async fn an_end_clears_everybody_and_a_late_one_keeps_a_newer_request() {
    for (kind, status) in [
        ("session.help_taken", "taken"),
        ("session.help_resolved", "expired"),
        ("session.help_cancelled", "cancelled"),
    ] {
        let (_root, app, ana) = planes(&["sam", "eve"]).await;
        ask(&ana, "h1", today(), &["sam", "eve"]).await;
        // Staged twice, alerted once.
        ask(&ana, "h1", today(), &["sam", "eve"]).await;
        relay_all(&app, &ana).await;
        assert_eq!(alerts(&app).await, ["eve h1", "sam h1"]);
        assert_eq!(queued(&app).await, ["eve waiting", "sam waiting"]);
        end(&ana, "h1", kind, status).await;
        relay_all(&app, &ana).await;
        assert!(alerts(&app).await.is_empty(), "{kind}");
        assert_eq!(queued(&app).await, ["eve dropped", "sam dropped"]);

        ask(&ana, "h2", today() + 1, &["sam"]).await;
        end(&ana, "h1", kind, "late").await;
        relay_all(&app, &ana).await;
        assert_eq!(alerts(&app).await, ["sam h2"], "{kind}");
        assert_eq!(
            queued(&app).await,
            ["eve dropped", "sam dropped", "sam waiting"]
        );
    }
}

#[tokio::test]
async fn a_long_queue_never_drops_an_alert() {
    let (_root, app, ana) = planes(&[]).await;
    sqlx::query(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<9500) \
         INSERT INTO notification_stage(event_id,type,session_id,agent_id,actor,payload,created_at) \
         SELECT 'filler-'||i,'run.started','s','helper','runtime','{}',0 FROM n",
    )
    .execute(&ana)
    .await
    .unwrap();
    ask(&ana, "h1", today(), &["sam"]).await;
    relay_all(&app, &ana).await;
    assert_eq!(alerts(&app).await, ["sam h1"]);
}

#[tokio::test]
async fn a_request_is_reminded_of_once() {
    let (_root, app, ana) = planes(&["sam"]).await;
    let at = today();
    ask(&ana, "h1", at, &["sam"]).await;
    relay_all(&app, &ana).await;
    let mut conn = app.acquire().await.unwrap();
    let help = request("h1", at);
    let sam = names(&["sam"]);
    assert!(remind(&mut conn, &help, &sam, at + 86_400).await.unwrap());
    assert!(!remind(&mut conn, &help, &sam, at + 90_000).await.unwrap());
    let ids: Vec<String> = sqlx::query_scalar("SELECT event_id FROM push_job ORDER BY id")
        .fetch_all(&app)
        .await
        .unwrap();
    assert_eq!(
        ids,
        ["ana:help:h1:push:ask:sam", "ana:help:h1:push:remind:sam"]
    );
    // Gone: nothing is sent.
    clear(&mut conn, "ana", "s", "h1", at).await.unwrap();
    assert!(!remind(&mut conn, &help, &sam, at + 99_000).await.unwrap());
}
