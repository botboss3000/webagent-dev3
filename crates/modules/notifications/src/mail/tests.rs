// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::outbox::{self, NewMail, Outcome, Queued};
use super::smtp::{self, Wire};
use super::*;
use sqlx::{Row, SqlitePool};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const SHIPPED: &[u8] = include_bytes!("../../../../../config/notifications/mail.json");

/// Set-up settings for tests. The shipped file is live (an administrator may change it on the
/// server), so only its shape comes from it: every value a test depends on is fixed here.
fn configured() -> Settings {
    let mut value: serde_json::Value = serde_json::from_slice(SHIPPED).unwrap();
    value["limits"] = serde_json::json!({"per_minute": 30, "per_day": 500,
        "per_address_per_hour": 3, "per_address_per_day": 6,
        "verification_per_account_per_hour": 3, "verification_per_account_per_day": 10});
    value["retry_minutes"] = serde_json::json!([1, 5, 15]);
    value["smtp"]["port"] = 465.into();
    value["smtp"]["tls"] = "implicit".into();
    value["smtp"]["host"] = "smtp.example.com".into();
    value["smtp"]["username"] = "sender".into();
    value["smtp"]["from_address"] = "noreply@example.com".into();
    value["app_url"] = "https://app.example.com".into();
    Settings::parse(&serde_json::to_vec(&value).unwrap()).unwrap()
}

async fn pool() -> (tempfile::TempDir, SqlitePool) {
    let dir = tempfile::tempdir().unwrap();
    let pool = webagent_storage::pool::open_pool(&dir.path().join("app.db"), true, false)
        .await
        .unwrap();
    outbox::schema(&pool).await.unwrap();
    (dir, pool)
}

fn mail<'a>(lookup: &'a [u8], expires_at: i64) -> NewMail<'a> {
    NewMail {
        user_id: "admin",
        kind: "test",
        to_lookup: lookup,
        expires_at,
        content: serde_json::to_vec(&test_message("owner@example.com").to_value()).unwrap(),
    }
}

async fn queue(pool: &SqlitePool, limits: &Limits, lookup: &[u8], now: i64) -> Queued {
    let mut tx = pool.begin().await.unwrap();
    let queued = outbox::queue(&mut tx, limits, mail(lookup, now + 3_600), now)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    queued
}

async fn row(pool: &SqlitePool, id: i64) -> (String, Option<Vec<u8>>, i64, Option<String>) {
    let row =
        sqlx::query("SELECT status,content,next_try_at,last_error FROM mail_outbox WHERE id=?")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    (
        row.get("status"),
        row.get("content"),
        row.get("next_try_at"),
        row.get("last_error"),
    )
}

#[test]
fn shipped_settings_parse_and_blank_ones_are_not_set_up() {
    // The shipped file is live and may be filled in on the server: check only that it parses,
    // and "not set up" on a copy with the server and app address blanked.
    Settings::parse(SHIPPED).unwrap();
    let mut blank: serde_json::Value = serde_json::from_slice(SHIPPED).unwrap();
    blank["smtp"]["host"] = "".into();
    blank["app_url"] = "".into();
    assert!(!Settings::parse(&serde_json::to_vec(&blank).unwrap())
        .unwrap()
        .configured());
    assert!(configured().configured());
    assert_eq!(configured().view()["configured"], true);
}

#[test]
fn settings_refuse_unknown_keys_header_text_and_bad_values() {
    let base: serde_json::Value = serde_json::from_slice(SHIPPED).unwrap();
    let refused = |change: &dyn Fn(&mut serde_json::Value)| {
        let mut value = base.clone();
        change(&mut value);
        Settings::parse(&serde_json::to_vec(&value).unwrap()).is_err()
    };
    assert!(refused(&|v| v["smtp"]["extra"] = 1.into()));
    assert!(refused(&|v| v["smtp"]["tls"] = "none".into()));
    assert!(refused(&|v| v["smtp"]["from_name"] = "Web\"Agent".into()));
    assert!(refused(&|v| v["smtp"]["from_name"] = "Web\r\nBcc: x".into()));
    assert!(refused(
        &|v| v["smtp"]["host"] = "smtp.example.com:25".into()
    ));
    assert!(refused(
        &|v| v["smtp"]["from_address"] = "not an address".into()
    ));
    assert!(refused(&|v| v["app_url"] = "http://app.example.com".into()));
    assert!(refused(
        &|v| v["app_url"] = "https://app.example.com/path".into()
    ));
    assert!(refused(&|v| v["limits"]["per_minute"] = 0.into()));
    assert!(refused(
        &|v| v["retry_minutes"] = serde_json::json!([1, 2, 3, 4, 5, 6])
    ));
    assert!(!refused(
        &|v| v["app_url"] = "https://app.example.com:8443".into()
    ));
}

#[test]
fn addresses_are_plain_and_cannot_extend_a_header() {
    for good in ["a@b.co", "first.last+tag@mail.example.org"] {
        assert!(valid_address(good), "{good}");
    }
    let long = format!("{}@example.com", "a".repeat(250));
    for bad in [
        "a b@c.de",
        "a@b",
        "a@@b.co",
        "a@b.co\r\nBcc: x@y.z",
        "<a@b.co>",
        "a@b..co",
        ".a@b.co",
        "a@-b.co",
        "ä@b.co",
        long.as_str(),
    ] {
        assert!(!valid_address(bad), "{bad}");
    }
}

#[cfg(unix)]
#[test]
fn password_file_readable_by_others_is_refused_and_0640_accepted() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("line");
    let line = concat!("fixture", "-line");
    std::fs::write(&path, format!("{line}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(smtp::read_password(&path).is_err());
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    assert_eq!(smtp::read_password(&path).unwrap(), line);
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    assert!(smtp::read_password(&link).is_err());
    assert!(smtp::read_password(&dir.path().join("missing")).is_err());
    std::fs::write(&path, "\n").unwrap();
    assert!(smtp::read_password(&path).is_err());
}

#[test]
fn dates_are_rfc_5322() {
    assert_eq!(smtp::date(0), "Thu, 01 Jan 1970 00:00:00 +0000");
    assert_eq!(smtp::date(951_782_400), "Tue, 29 Feb 2000 00:00:00 +0000");
    assert_eq!(smtp::date(1_795_609_759), "Wed, 25 Nov 2026 12:29:19 +0000");
}

#[test]
fn only_public_addresses_are_dialled() {
    for private in [
        "127.0.0.1",
        "10.1.2.3",
        "172.17.0.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.87.9.65",
        "0.0.0.0",
        "::1",
        "fd00::1",
        "fe80::1",
        "::ffff:10.0.0.1",
    ] {
        assert!(!smtp::is_public(private.parse().unwrap()), "{private}");
    }
    for public in ["93.184.216.34", "2606:2800:220:1::1"] {
        assert!(smtp::is_public(public.parse().unwrap()), "{public}");
    }
}

#[test]
fn message_has_fixed_headers_and_doubled_leading_dots() {
    let mut message = test_message("owner@example.com");
    message.body = "line one\n.hidden\nend".into();
    let text = smtp::format(&configured(), &message, 0);
    assert!(
        text.starts_with("From: \"WebAgent\" <noreply@example.com>\r\nTo: <owner@example.com>\r\n")
    );
    assert!(text.contains(&format!("Subject: {} test mail\r\n", brand::name())));
    assert!(text.contains("Date: Thu, 01 Jan 1970 00:00:00 +0000\r\n"));
    assert!(text.contains("\r\n\r\nline one\r\n..hidden\r\nend\r\n.\r\n"));
    assert!(!text.contains("\n\n"));
}

#[tokio::test]
async fn caps_hold_the_mail_over_the_limit_and_count_it() {
    let (_dir, pool) = pool().await;
    let limits = Limits {
        per_minute: 2,
        per_day: 10,
        per_address_per_hour: 3,
        per_address_per_day: 6,
        verification_per_account_per_hour: 3,
        verification_per_account_per_day: 10,
    };
    let now = 1_000_000;
    assert_eq!(queue(&pool, &limits, b"one", now).await, Queued::Queued);
    assert_eq!(queue(&pool, &limits, b"two", now).await, Queued::Queued);
    // The third in the same minute is held back, with no content kept.
    assert_eq!(queue(&pool, &limits, b"three", now).await, Queued::Held);
    let held = row(&pool, 3).await;
    assert_eq!(held.0, "held");
    assert!(held.1.is_none());
    // One address: the fourth in an hour is held, the third was queued.
    let later = now + 120;
    for minute in 0..3 {
        assert_eq!(
            queue(&pool, &limits, b"same", later + minute * 61).await,
            Queued::Queued
        );
    }
    assert_eq!(
        queue(&pool, &limits, b"same", later + 200).await,
        Queued::Held
    );
    let counts = outbox::counts(&pool, later + 200).await.unwrap();
    assert_eq!(counts["waiting"], 5);
    assert_eq!(counts["last_day"]["held"], 2);
    // An unknown kind is refused outright.
    let mut tx = pool.begin().await.unwrap();
    let mut other = mail(b"x", now);
    other.kind = "newsletter";
    assert!(outbox::queue(&mut tx, &limits, other, now).await.is_err());
}

#[tokio::test]
async fn each_pool_counts_only_itself_and_warnings_only_per_address() {
    let (_dir, pool) = pool().await;
    let limits = Limits {
        per_minute: 2,
        per_day: 10,
        per_address_per_hour: 3,
        per_address_per_day: 6,
        verification_per_account_per_hour: 3,
        verification_per_account_per_day: 10,
    };
    let now = 1_000_000;
    let send = |kind: &'static str, to: &'static [u8], at: i64| {
        let pool = pool.clone();
        let mut new = mail(to, at + 3_600);
        new.kind = kind;
        async move {
            let mut tx = pool.begin().await.unwrap();
            let queued = outbox::queue(&mut tx, &limits, new, at).await.unwrap();
            tx.commit().await.unwrap();
            queued
        }
    };
    let admits = |kind: &'static str, to: &'static [u8], at: i64| {
        let pool = pool.clone();
        async move {
            let mut tx = pool.begin().await.unwrap();
            outbox::admits(&mut tx, outbox::TABLE, &limits, kind, to, at)
                .await
                .unwrap()
        }
    };
    // Mail anyone can cause fills the address's hour: the next one is held.
    for minute in 0..3 {
        assert_eq!(
            send("password_reset", b"owner", now + minute * 61).await,
            Queued::Queued
        );
    }
    assert_eq!(
        send("password_reset", b"owner", now + 200).await,
        Queued::Held
    );
    // A warning to the same address still goes out.
    assert_eq!(
        send("password_changed", b"owner", now + 200).await,
        Queued::Queued
    );
    // Other accounts' warnings fill the app-wide minute (2): warnings ignore it.
    assert_eq!(
        send("password_changed", b"other1", now + 300).await,
        Queued::Queued
    );
    assert_eq!(
        send("password_changed", b"other2", now + 300).await,
        Queued::Queued
    );
    assert_eq!(
        send("sign_in_changed", b"owner", now + 300).await,
        Queued::Queued
    );
    assert_eq!(
        send("recovery_code_used", b"owner", now + 301).await,
        Queued::Queued
    );
    // The owner's warnings hour is now full (3); an address warning still goes out.
    assert!(!admits("sign_in_changed", b"owner", now + 302).await);
    assert!(admits("address_changed", b"owner", now + 302).await);
    assert!(!admits("verify_email", b"owner", now + 302).await);
    // Device mails: one an hour per address, whatever else was sent.
    assert!(admits("push_device_added", b"owner", now + 302).await);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO mail_outbox(user_id,kind,to_lookup,created_at,next_try_at,expires_at,\
         status) VALUES('admin','push_device_added',?,?,?,?,'sent')",
    )
    .bind(&b"owner"[..])
    .bind(now + 303)
    .bind(now + 303)
    .bind(now + 9_999)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert!(!admits("push_device_added", b"owner", now + 304).await);
    assert!(admits("push_device_added", b"owner", now + 303 + 3_601).await);
}

#[tokio::test]
async fn temporary_failures_retry_then_give_up_and_permanent_ones_stop() {
    let (_dir, pool) = pool().await;
    let limits = configured().limits;
    let retry = [1, 5, 15];
    let now = 2_000_000;
    queue(&pool, &limits, b"a", now).await;
    let mut at = now;
    for (attempt, wait) in retry.iter().enumerate() {
        let claimed = outbox::claim(&pool, at).await.unwrap().unwrap();
        assert_eq!(claimed.attempts, i64::try_from(attempt).unwrap() + 1);
        outbox::finish(
            &pool,
            &claimed,
            &Outcome::Temporary("smtp 451".into()),
            &retry,
            at,
        )
        .await
        .unwrap();
        let (status, content, next, error) = row(&pool, claimed.id).await;
        assert_eq!(
            (status.as_str(), error.as_deref()),
            ("queued", Some("smtp 451"))
        );
        assert!(content.is_some());
        assert_eq!(next, at + wait * 60);
        // Not due before its wait.
        assert!(outbox::claim(&pool, next - 1).await.unwrap().is_none());
        at = next;
    }
    let claimed = outbox::claim(&pool, at).await.unwrap().unwrap();
    outbox::finish(
        &pool,
        &claimed,
        &Outcome::Temporary("connect".into()),
        &retry,
        at,
    )
    .await
    .unwrap();
    let (status, content, _, _) = row(&pool, claimed.id).await;
    assert_eq!(status, "failed");
    assert!(content.is_none(), "a given-up mail keeps no content");

    queue(&pool, &limits, b"b", at).await;
    let claimed = outbox::claim(&pool, at).await.unwrap().unwrap();
    outbox::finish(
        &pool,
        &claimed,
        &Outcome::Permanent("smtp 550".into()),
        &retry,
        at,
    )
    .await
    .unwrap();
    let (status, content, _, error) = row(&pool, claimed.id).await;
    assert_eq!(
        (status.as_str(), error.as_deref()),
        ("failed", Some("smtp 550"))
    );
    assert!(content.is_none());
    let counts = outbox::counts(&pool, at).await.unwrap();
    assert_eq!(counts["last_day"]["failed"], 2);
    assert_eq!(counts["last_error"], "smtp 550");
    assert_eq!(counts["waiting"], 0);
}

#[tokio::test]
async fn expired_mail_is_dropped_not_sent_and_old_rows_are_deleted() {
    let (_dir, pool) = pool().await;
    let limits = configured().limits;
    let now = 3_000_000;
    let mut tx = pool.begin().await.unwrap();
    outbox::queue(&mut tx, &limits, mail(b"a", now + 10), now)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    // Due, but past its expiry when the sender looks: retention drops it, nothing is claimed.
    let mut conn = pool.acquire().await.unwrap();
    outbox::prune(&mut conn, now + 10).await.unwrap();
    drop(conn);
    assert!(outbox::claim(&pool, now + 10).await.unwrap().is_none());
    let (status, content, _, _) = row(&pool, 1).await;
    assert_eq!(status, "dropped");
    assert!(content.is_none());
    // Seven days after it finished the row (counts only) is deleted.
    let mut conn = pool.acquire().await.unwrap();
    outbox::prune(&mut conn, now + 10 + outbox::RETENTION_SECONDS - 1)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query("SELECT 1 FROM mail_outbox")
            .fetch_all(&mut *conn)
            .await
            .unwrap()
            .len(),
        1
    );
    outbox::prune(&mut conn, now + 11 + outbox::RETENTION_SECONDS)
        .await
        .unwrap();
    assert!(sqlx::query("SELECT 1 FROM mail_outbox")
        .fetch_all(&mut *conn)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn a_restart_requeues_mail_that_was_being_sent() {
    let (_dir, pool) = pool().await;
    queue(&pool, &configured().limits, b"a", 10).await;
    let claimed = outbox::claim(&pool, 10).await.unwrap().unwrap();
    assert_eq!(row(&pool, claimed.id).await.0, "sending");
    assert_eq!(outbox::recover(&pool).await.unwrap(), 1);
    assert_eq!(row(&pool, claimed.id).await.0, "queued");
    assert_eq!(outbox::next_due(&pool).await.unwrap(), Some(10));
}

/// A scripted submission server on loopback: answers each command, records what it got.
/// `rcpt` is its reply to `RCPT TO`.
async fn fake_server(rcpt: &'static str) -> (u16, tokio::task::JoinHandle<Vec<String>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let (read, mut write) = stream.into_split();
        let mut lines = BufReader::new(read).lines();
        let mut seen = Vec::new();
        write.write_all(b"220 fake ready\r\n").await.unwrap();
        let mut data = false;
        while let Some(line) = lines.next_line().await.unwrap() {
            seen.push(line.clone());
            let answer = if data {
                if line != "." {
                    continue;
                }
                data = false;
                "250 queued\r\n"
            } else if line.starts_with("EHLO") {
                "250-fake\r\n250-SIZE 1000000\r\n250 AUTH LOGIN PLAIN\r\n"
            } else if line.starts_with("AUTH PLAIN") {
                "235 ok\r\n"
            } else if line.starts_with("MAIL FROM") {
                "250 ok\r\n"
            } else if line.starts_with("RCPT TO") {
                rcpt
            } else if line == "DATA" {
                data = true;
                "354 go on\r\n"
            } else if line == "QUIT" {
                write.write_all(b"221 bye\r\n").await.unwrap();
                break;
            } else {
                "500 what\r\n"
            };
            write.write_all(answer.as_bytes()).await.unwrap();
        }
        seen
    });
    (port, task)
}

async fn deliver_to(port: u16, settings: &Settings, message: &Message) -> Outcome {
    let stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap();
    let mut wire = Wire::new(stream);
    if let Err(outcome) = wire.greeting().await {
        return outcome;
    }
    let line = concat!("fixture", "-line");
    wire.deliver(
        "app.example.com",
        &settings.username,
        line,
        &settings.from_address,
        &message.to,
        &smtp::format(settings, message, 0),
    )
    .await
}

#[tokio::test]
async fn queued_mail_is_delivered_and_its_content_deleted_but_the_row_kept() {
    let (_dir, pool) = pool().await;
    let settings = configured();
    queue(&pool, &settings.limits, b"a", 100).await;
    let claimed = outbox::claim(&pool, 100).await.unwrap().unwrap();
    let message = Message::from_value(&serde_json::from_slice(&claimed.content).unwrap()).unwrap();
    let (port, server) = fake_server("250 ok\r\n").await;
    let outcome = deliver_to(port, &settings, &message).await;
    assert_eq!(outcome, Outcome::Sent);
    outbox::finish(&pool, &claimed, &outcome, &settings.retry_minutes, 101)
        .await
        .unwrap();
    let seen = server.await.unwrap();
    let auth = seen
        .iter()
        .find(|line| line.starts_with("AUTH PLAIN "))
        .unwrap();
    let decoded = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        auth.trim_start_matches("AUTH PLAIN "),
    )
    .unwrap();
    assert_eq!(
        decoded,
        format!("\0sender\0{}", concat!("fixture", "-line")).into_bytes()
    );
    assert!(seen.contains(&"MAIL FROM:<noreply@example.com>".to_owned()));
    assert!(seen.contains(&"RCPT TO:<owner@example.com>".to_owned()));
    assert!(seen.contains(&format!("Subject: {} test mail", brand::name())));
    let (status, content, _, _) = row(&pool, claimed.id).await;
    assert_eq!(status, "sent");
    assert!(content.is_none(), "the body is deleted once sent");
    let counts = outbox::counts(&pool, 101).await.unwrap();
    assert_eq!(counts["last_day"]["sent"], 1);
    assert_eq!(counts["last_sent_at"], 101);
}

#[tokio::test]
async fn smtp_4xx_is_temporary_and_5xx_permanent() {
    let settings = configured();
    let message = test_message("owner@example.com");
    let (port, server) = fake_server("451 try later\r\n").await;
    assert_eq!(
        deliver_to(port, &settings, &message).await,
        Outcome::Temporary("smtp 451".into())
    );
    drop(server);
    let (port, server) = fake_server("550 no such user\r\n").await;
    assert_eq!(
        deliver_to(port, &settings, &message).await,
        Outcome::Permanent("smtp 550".into())
    );
    drop(server);
}

#[tokio::test]
async fn an_older_outbox_gets_its_column_and_takes_a_mail_over_once() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    // The previous release's table, with a mail that waits.
    sqlx::raw_sql(
        "CREATE TABLE mail_outbox(id INTEGER PRIMARY KEY AUTOINCREMENT,user_id TEXT NOT NULL,
            kind TEXT NOT NULL,to_lookup BLOB NOT NULL,created_at INTEGER NOT NULL,
            next_try_at INTEGER NOT NULL,expires_at INTEGER NOT NULL,
            attempts INTEGER NOT NULL DEFAULT 0,status TEXT NOT NULL,finished_at INTEGER,
            last_error TEXT,content BLOB);
        INSERT INTO mail_outbox(user_id,kind,to_lookup,created_at,next_try_at,expires_at,status,
            content) VALUES('u','verify_email',x'01',5,5,900,'queued',x'02');",
    )
    .execute(&pool)
    .await
    .unwrap();
    for _ in 0..2 {
        outbox::schema(&pool).await.unwrap();
    }
    let staged = |stage: &str, held: bool| outbox::Staged {
        stage: stage.to_owned(),
        user_id: "u".to_owned(),
        kind: "password_reset".to_owned(),
        to_lookup: vec![1],
        created_at: 10,
        expires_at: 900,
        held,
        content: (!held).then(|| vec![3]),
    };
    let limits = some_limits();
    for _ in 0..2 {
        outbox::take_over(&pool, Some(&limits), &staged("s1", false), 10)
            .await
            .unwrap();
        outbox::take_over(&pool, Some(&limits), &staged("s2", true), 10)
            .await
            .unwrap();
    }
    let rows: Vec<(String, Option<i64>)> =
        sqlx::query_as("SELECT status,finished_at FROM mail_outbox ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    let row = |status: &str, at| (status.to_owned(), at);
    assert_eq!(
        rows,
        [
            row("queued", None),
            row("queued", None),
            row("held", Some(10))
        ]
    );
    // Sent, then handed over again: it isn't sent a second time.
    for content in [vec![2], vec![3]] {
        let claimed = outbox::claim(&pool, 20).await.unwrap().unwrap();
        assert_eq!(claimed.content, content);
        outbox::finish(&pool, &claimed, &Outcome::Sent, &[], 20)
            .await
            .unwrap();
    }
    outbox::take_over(&pool, Some(&limits), &staged("s1", false), 20)
        .await
        .unwrap();
    assert!(outbox::claim(&pool, 30).await.unwrap().is_none());
}

#[tokio::test]
async fn the_limits_hold_for_all_groups_of_accounts_together() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    outbox::schema(&pool).await.unwrap();
    let limits = some_limits();
    let most = limits.per_address_per_hour;
    // One mail each from as many groups: no group is over the limit by itself.
    let staged = |n: i64, to: u8| outbox::Staged {
        stage: format!("s{to}-{n}"),
        user_id: format!("u{n}"),
        kind: "password_reset".to_owned(),
        to_lookup: vec![to],
        created_at: 10,
        expires_at: 900,
        held: false,
        content: Some(vec![3]),
    };
    for n in 0..=most {
        outbox::take_over(&pool, Some(&limits), &staged(n, 1), 10)
            .await
            .unwrap();
    }
    // Handed over again, the last one that fitted does not count against itself.
    outbox::take_over(&pool, Some(&limits), &staged(most - 1, 1), 11)
        .await
        .unwrap();
    outbox::take_over(&pool, Some(&limits), &staged(0, 2), 11)
        .await
        .unwrap();
    let rows: Vec<(String, String, bool)> =
        sqlx::query_as("SELECT stage,status,content IS NOT NULL FROM mail_outbox ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    let mut expected: Vec<_> = (0..most)
        .map(|n| (format!("s1-{n}"), "queued".to_owned(), true))
        .collect();
    expected.push((format!("s1-{most}"), "held".to_owned(), false));
    expected.push(("s2-0".to_owned(), "queued".to_owned(), true));
    assert_eq!(rows, expected);
}

/// Limits no test but that of the address limit comes near.
fn some_limits() -> Limits {
    Limits {
        per_minute: 100,
        per_day: 100,
        per_address_per_hour: 3,
        per_address_per_day: 10,
        verification_per_account_per_hour: 3,
        verification_per_account_per_day: 10,
    }
}

#[test]
fn a_reset_mail_names_the_agent_and_never_carries_a_link_of_its_owner() {
    let mail = |name| reset_message("a@example.com", "https://app.test/app#reset=x", name);
    let named = mail(ResetAccount::Agent(Some("Anna's Shop\r\nBcc: x@evil.test")));
    assert_eq!(
        named.subject,
        "Reset your password for Anna's Shop Bcc x evil test"
    );
    assert!(named.body.contains("the account for Anna's Shop"));
    assert!(!named.body.contains("evil.test"));
    for unnamed in [None, Some(" ./: ")] {
        let mail = mail(ResetAccount::Agent(unnamed));
        assert_eq!(mail.subject, "Reset your password");
        assert!(!mail.body.contains(&brand::name()));
    }
    assert!(mail(ResetAccount::App).subject.contains(&brand::name()));
}
