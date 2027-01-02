#![allow(clippy::unwrap_used)]
use super::*;
use crate::{ReadArgs, WriteArgs};

async fn tracker() -> (tempfile::TempDir, Issues) {
    let root = tempfile::tempdir().unwrap();
    let issues = Issues::open(root.path()).await.unwrap();
    (root, issues)
}

fn wish(agent: &str, what: &str, reference: &str) -> Proposal {
    check(&Proposal {
        agent: agent.into(),
        what: what.into(),
        example: "Ask it for the weather in Paris".into(),
        needs: String::new(),
        reference: reference.into(),
    })
    .unwrap()
}

fn bug(title: &str) -> WriteArgs {
    WriteArgs {
        action: "submit".into(),
        kind: Some("bug".into()),
        feature: Some("Chat".into()),
        title: Some(title.into()),
        symptom: Some(format!("{title} fails")),
        evidence: Some("error 500".into()),
        ..WriteArgs::default()
    }
}

/// Every table and row of the database, for a before/after comparison.
async fn dump(pool: &SqlitePool) -> Vec<String> {
    let mut rows = Vec::new();
    for table in ["entries", "comments", "links", "occurrences", "features"] {
        let columns: Vec<String> =
            sqlx::query_scalar(&format!("SELECT name FROM pragma_table_info('{table}')"))
                .fetch_all(pool)
                .await
                .unwrap();
        let list = columns
            .iter()
            .map(|column| format!("quote({column})"))
            .collect::<Vec<_>>()
            .join("||'|'||");
        let mut part: Vec<String> =
            sqlx::query_scalar(&format!("SELECT {list} FROM {table} ORDER BY rowid"))
                .fetch_all(pool)
                .await
                .unwrap();
        rows.push(format!("{table}:{}", part.len()));
        rows.append(&mut part);
    }
    rows
}

/// A database made before proposals (three kinds) is rebuilt once on open: every entry, id,
/// comment, link, occurrence and search answer stays, and the entry numbers keep counting on.
#[tokio::test]
async fn an_old_database_is_widened_once_and_keeps_everything() {
    let (root, issues) = tracker().await;
    let first = issues
        .submit(&bug("Saving a draft"), "s1", "u1")
        .await
        .unwrap()
        .unwrap();
    let second = issues
        .submit(&bug("Sending a photo"), "s1", "u1")
        .await
        .unwrap()
        .unwrap();
    let (a, b) = (
        first["entry"].as_i64().unwrap(),
        second["entry"].as_i64().unwrap(),
    );
    issues.comment(a, "looked at it", "admin").await.unwrap();
    issues.relate(a, b, "regards", "admin").await.unwrap();
    issues
        .occurrence(a, "again", "error 500", "s2", "u2")
        .await
        .unwrap();
    // Put the old rule back, as the live database has it, the way an older app made it.
    let pool = issues.pool.clone();
    let sql: String = sqlx::query_scalar("SELECT sql FROM sqlite_master WHERE name='entries'")
        .fetch_one(&pool)
        .await
        .unwrap();
    let old = sql.replace(
        crate::KIND_RULE,
        "CHECK(kind IN ('bug','improvement','friction'))",
    );
    // One transaction keeps the statements on one connection: the switch is per connection.
    let mut tx = pool.begin().await.unwrap();
    let version: i64 = sqlx::query_scalar("PRAGMA schema_version")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    sqlx::query("PRAGMA writable_schema=ON")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE sqlite_master SET sql=? WHERE name='entries'")
        .bind(&old)
        .execute(&mut *tx)
        .await
        .unwrap();
    let bump = format!("PRAGMA schema_version={}", version + 1);
    sqlx::query(&bump).execute(&mut *tx).await.unwrap();
    sqlx::query("PRAGMA writable_schema=OFF")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    // A fresh connection reads the changed schema.
    pool.close().await;
    let pool = webagent_storage::pool::open_pool(&root.path().join("db/issues.db"), false, false)
        .await
        .unwrap();
    let before = dump(&pool).await;
    assert!(widen_kinds(&pool).await.unwrap(), "the old rule is rebuilt");
    assert!(
        !widen_kinds(&pool).await.unwrap(),
        "a second run changes nothing"
    );
    assert_eq!(dump(&pool).await, before);
    // The changed definition must parse for a brand-new connection, not only for this one.
    pool.close().await;
    let pool = webagent_storage::pool::open_pool(&root.path().join("db/issues.db"), false, false)
        .await
        .unwrap();
    assert_eq!(dump(&pool).await, before);
    let issues = Issues { pool };
    let found = issues
        .search(&ReadArgs {
            action: "search".into(),
            query: Some("draft".into()),
            ..ReadArgs::default()
        })
        .await
        .unwrap();
    assert!(found.to_string().contains("Saving a draft"), "{found}");
    let links = issues.get(a).await.unwrap().unwrap()["links"].clone();
    assert_eq!(links.as_array().unwrap().len(), 1, "{links}");
    sqlx::raw_sql(SCHEMA).execute(&issues.pool).await.unwrap();
    let refused = sqlx::query(
        "INSERT INTO entries(feature_id,kind,title,body,created_by,created_at,updated_at)
         VALUES(1,'nonsense','t','b','u',0,0)",
    )
    .execute(&issues.pool)
    .await;
    assert!(refused.is_err(), "the rule still refuses unknown kinds");
    let filed = issues
        .propose(&wish("agent1", "Read my calendar", "r1"), "u1", 5)
        .await
        .unwrap()
        .unwrap();
    assert!(filed["entry"].as_i64().unwrap() > b, "{filed}");
}

/// A person sees only their own proposals, and a resend with the same reference files nothing new.
#[tokio::test]
async fn a_user_sees_only_their_own_proposals() {
    let (_root, issues) = tracker().await;
    let mine = issues
        .propose(&wish("a1", "Read my calendar", "r1"), "alice", 5)
        .await
        .unwrap()
        .unwrap();
    let again = issues
        .propose(&wish("a1", "Read my calendar", "r1"), "alice", 5)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(mine["entry"], again["entry"]);
    issues
        .propose(&wish("b1", "Book a table", "r1"), "bob", 5)
        .await
        .unwrap()
        .unwrap();
    let own = issues.own_proposals("alice").await.unwrap();
    assert_eq!(own.len(), 1);
    assert_eq!(own[0]["title"], "Read my calendar");
    assert_eq!(own[0]["stage"], "submitted");
    assert!(own[0].get("body").is_none() && own[0].get("priority").is_none());
    let entry = issues
        .get(mine["entry"].as_i64().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(entry["entry"]["kind"], KIND);
    assert!(entry["entry"]["body"]
        .as_str()
        .unwrap()
        .starts_with(UNTRUSTED_HEADING));
}

/// The open limit counts only proposals still open.
#[tokio::test]
async fn the_open_limit_counts_open_proposals() {
    let (_root, issues) = tracker().await;
    let first = issues
        .propose(&wish("a", "One", "1"), "u", 2)
        .await
        .unwrap()
        .unwrap();
    issues
        .propose(&wish("a", "Two", "2"), "u", 2)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        issues
            .propose(&wish("a", "Three", "3"), "u", 2)
            .await
            .unwrap(),
        Err(Limit(2))
    );
    let entry = first["entry"].as_i64().unwrap();
    assert!(issues.set_stage(entry, "declined", "").await.is_err());
    assert!(issues
        .set_stage(entry, "declined", "Already built as Calendar")
        .await
        .unwrap());
    assert!(issues
        .propose(&wish("a", "Three", "3"), "u", 2)
        .await
        .unwrap()
        .is_ok());
    assert!(issues.set_stage(entry, "nonsense", "").await.is_err());
}

/// Merging a duplicate keeps every proposer on the canonical entry.
#[tokio::test]
async fn merge_keeps_every_proposer() {
    let (_root, issues) = tracker().await;
    let a = issues
        .propose(&wish("a1", "Calendar reading", "r"), "alice", 5)
        .await
        .unwrap()
        .unwrap();
    let b = issues
        .propose(&wish("b1", "Read calendars", "r"), "bob", 5)
        .await
        .unwrap()
        .unwrap();
    let (a, b) = (a["entry"].as_i64().unwrap(), b["entry"].as_i64().unwrap());
    assert_eq!(issues.merge(b, a, "admin").await.unwrap()["merged"], true);
    let proposers = issues.proposers(a).await.unwrap();
    let users: Vec<_> = proposers
        .iter()
        .map(|row| row["user"].as_str().unwrap())
        .collect();
    assert_eq!(users, ["alice", "bob"]);
    let bobs = issues.own_proposals("bob").await.unwrap();
    assert_eq!(bobs[0]["entry"], a);
    assert_eq!(
        bobs[0]["title"], "Read calendars",
        "Bob reads his own words, not Alice's"
    );
}

#[tokio::test]
async fn a_closed_entry_ends_its_proposal() {
    let (_root, issues) = tracker().await;
    let mut entries = Vec::new();
    for n in 0..2 {
        let made = issues
            .propose(
                &wish("a1", &format!("Wish {n}"), &format!("r{n}")),
                "alice",
                2,
            )
            .await
            .unwrap()
            .unwrap();
        entries.push(made["entry"].as_i64().unwrap());
    }
    assert!(issues
        .propose(&wish("a1", "Third", "r2"), "alice", 2)
        .await
        .unwrap()
        .is_err());
    issues
        .resolve(&entries[..1], "resolved", "", "internal note")
        .await
        .unwrap();
    issues
        .resolve(&entries[1..], "wontfix", "", "internal note")
        .await
        .unwrap();
    let own = issues.own_proposals("alice").await.unwrap();
    let stage = |entry: i64| {
        own.iter()
            .find(|row| row["entry"] == entry)
            .unwrap()
            .clone()
    };
    assert_eq!(stage(entries[0])["stage"], "done");
    assert_eq!(stage(entries[1])["stage"], "declined");
    assert_eq!(
        stage(entries[1])["stage_reason"],
        "Closed by the administrators"
    );
    assert!(issues
        .propose(&wish("a1", "Third", "r2"), "alice", 2)
        .await
        .unwrap()
        .is_ok());
}

#[test]
fn the_live_setting_is_checked() {
    let limit =
        |text: &str| Settings::parse(text.as_bytes()).map(|settings| settings.open_per_user);
    assert_eq!(
        limit(r#"{"open_per_user": 5, "_instructions": "x"}"#).unwrap(),
        5
    );
    for bad in [
        r#"{"open_per_user": 0}"#,
        r#"{"open_per_user": 51}"#,
        r#"{"open_per_user": 5, "more": 1}"#,
    ] {
        assert!(limit(bad).is_err(), "{bad}");
    }
    let shipped = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../config/issue_reporting/proposals.json"
    ))
    .unwrap();
    assert_eq!(
        Settings::parse(&shipped).unwrap().open_per_user,
        DEFAULT_OPEN_LIMIT
    );
}

#[test]
fn the_form_is_checked() {
    let blank = Proposal {
        agent: "a".into(),
        reference: "r".into(),
        ..Proposal::default()
    };
    assert!(check(&blank).is_err());
    let long = Proposal {
        what: "x".repeat(2_001),
        example: "e".into(),
        ..blank.clone()
    };
    assert!(check(&long).is_err());
    let hidden = Proposal {
        what: "Cal\u{200b}endar\u{7}".into(),
        example: "e".into(),
        ..blank
    };
    assert_eq!(check(&hidden).unwrap().what, "Calendar");
    assert_eq!(title_of(&"y".repeat(150)).chars().count(), 100);
}
