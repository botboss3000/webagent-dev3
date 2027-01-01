// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use serde_json::json;
use std::sync::Mutex;
use webagent_host_core::now;

#[path = "help_alerts_fixture_tests.rs"]
mod fixture;
use fixture::{team, Team, AGENT, CHAT};

/// Ends a request as the chat's code does, and keeps which.
struct Ends<'a> {
    team: &'a Team,
    seen: Mutex<Vec<RanOut>>,
}

impl<'a> Ends<'a> {
    fn new(team: &'a Team) -> Self {
        Self {
            team,
            seen: Mutex::default(),
        }
    }

    async fn end(&self, ran_out: RanOut) -> Result<()> {
        self.team.help(&ran_out.request_id, "expired", now()).await;
        self.seen.lock().unwrap().push(ran_out);
        Ok(())
    }

    async fn pass(&self, at: u64) -> Passed {
        pass(&self.team.store, at, |ran_out| self.end(ran_out))
            .await
            .unwrap()
    }
}

fn after_reminder(asked: u64) -> u64 {
    asked + u64::from(settings().help_reminder_hours) * 3_600
}

fn after_the_end(asked: u64) -> u64 {
    asked + u64::from(settings().help_open_days) * 86_400
}

async fn reminders(team: &Team) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM push_job WHERE instr(event_id,':push:remind:')>0")
        .fetch_one(&team.store.app_pool)
        .await
        .unwrap()
}

#[tokio::test]
async fn the_owner_and_active_operators_are_alerted_and_nobody_else() {
    let team = team().await;
    let store = &team.store;
    let people = |asker: &'static str, owner: &'static str| async move {
        recipients(store, AGENT, asker, owner).await.unwrap()
    };
    // Not the administrator, who is neither, nor a member, a removed or suspended Operator, or a
    // test account.
    assert_eq!(people("ana", "ana").await, ["olga", "oscar"]);
    // Never whoever asked, nor the chat's owner.
    assert_eq!(people("oscar", "ana").await, ["olga"]);
    assert_eq!(people("ana", "olga").await, ["oscar"]);
    assert!(people("oscar", "olga").await.is_empty());
    assert!(anybody_to_alert(store, AGENT, "ana", "olga").await.unwrap());
    assert!(!anybody_to_alert(store, AGENT, "oscar", "olga")
        .await
        .unwrap());
    // Nobody ordinary may join a test account's chat.
    assert!(people("tess", "tess").await.is_empty());
    assert!(recipients(store, "missing", "ana", "ana")
        .await
        .unwrap()
        .is_empty());
    // An administrator who is an Operator of the agent is one of them.
    team.member("admin", "member", true).await;
    assert_eq!(people("ana", "ana").await, ["olga", "admin", "oscar"]);
    // A suspended owner takes the agent from its Operators as well.
    team.account("olga", "free", "suspended").await;
    assert!(people("ana", "ana").await.is_empty());
}

/// An owner or Operator whose account cannot be read is not alerted; the others are.
#[tokio::test]
async fn an_unreadable_account_keeps_no_other_staff_from_being_alerted() {
    for (broken, left) in [("olga", "oscar"), ("oscar", "olga")] {
        let team = team().await;
        let store = &team.store;
        sqlx::query("UPDATE user_accounts SET value=zeroblob(8) WHERE user_id=?")
            .bind(broken)
            .execute(&store.accounts_pool)
            .await
            .unwrap();
        let people = recipients(store, AGENT, "ana", "ana").await.unwrap();
        // Nobody helps for an agent whose owner cannot be read, as for a suspended owner.
        let expected: &[&str] = if broken == "olga" { &[] } else { &[left] };
        assert_eq!(people, expected, "{broken}");
        assert!(is_staff(store, broken, AGENT).await.is_err(), "{broken}");
    }
}

#[tokio::test]
async fn staff_of_any_agent_are_its_owner_and_active_operators() {
    let team = team().await;
    for (user, staff) in [
        ("olga", true),
        ("oscar", true),
        ("vera", false),
        ("rene", false),
        ("susan", false),
        ("tess", false),
        ("ana", false),
        ("nobody", false),
        // The built-in agent is the first administrator's.
        ("admin", true),
    ] {
        let found = is_staff_of_any_agent(&team.store, user).await.unwrap();
        assert_eq!(found, staff, "{user}");
    }
    assert!(!is_staff(&team.store, "admin", AGENT).await.unwrap());
}

#[tokio::test]
async fn a_request_waits_only_while_it_is_the_open_one() {
    let team = team().await;
    let at = now();
    let help = team.help("h1", "pending", at).await;
    let look = |request: &'static str, at| {
        let store = &team.store;
        async move { waiting(store, "ana", CHAT, request, at).await.unwrap() }
    };
    let open = look("h1", at).await.unwrap();
    assert_eq!((open.agent_id.as_str(), &open.request), (AGENT, &help));
    assert!(open.may_join && !open.ran_out);
    assert_eq!(look("h0", at).await, None);
    let late = look("h1", after_the_end(at)).await.unwrap();
    assert!(late.ran_out);
    // A chat its owner made private is closed to staff again; an archived one cannot be joined.
    team.chat("private", "active").await;
    assert!(!look("h1", at).await.unwrap().may_join);
    team.chat("operator_reviewable", "archived").await;
    assert!(!look("h1", at).await.unwrap().may_join);
    team.chat("operator_reviewable", "active").await;
    for ended in ["asking", "taken", "closed", "cancelled", "expired"] {
        team.help("h1", ended, at).await;
        assert_eq!(look("h1", at).await, None, "{ended}");
    }
    team.help("h1", "pending", at).await;
    let other = waiting(&team.store, "olga", CHAT, "h1", at).await;
    assert_eq!(other.unwrap(), None);
    team.chat("operator_reviewable", "deleted").await;
    assert_eq!(look("h1", at).await, None);
}

#[tokio::test]
async fn a_pass_reminds_once_and_ends_what_ran_out() {
    let team = team().await;
    team.device("olga").await;
    let asked = now();
    team.ask("h1", asked).await;
    assert_eq!(team.alerts().await, ["olga h1", "oscar h1"]);
    let ends = Ends::new(&team);
    assert_eq!(ends.pass(asked + 60).await, Passed::default());
    let due = after_reminder(asked);
    assert_eq!(ends.pass(due).await.reminded, 1);
    assert_eq!(reminders(&team).await, 1);
    // Again in the same hour, or after a restart: once is once.
    assert_eq!(ends.pass(due + 1).await, Passed::default());
    assert_eq!(reminders(&team).await, 1);

    assert_eq!(ends.pass(after_the_end(asked)).await.expired, 1);
    let ran_out = RanOut {
        owner_id: "ana".into(),
        session_id: CHAT.into(),
        request_id: "h1".into(),
    };
    assert_eq!(*ends.seen.lock().unwrap(), [ran_out]);
    // The event of the end clears the alerts; a pass that finds them still there does it too.
    let again = ends.pass(after_the_end(asked)).await;
    assert_eq!((again.expired, again.gone), (0, 1));
    assert!(team.alerts().await.is_empty());
    assert_eq!(ends.pass(after_the_end(asked)).await, Passed::default());
}

#[tokio::test]
async fn an_end_that_failed_is_tried_again() {
    let team = team().await;
    let asked = now();
    team.ask("h1", asked).await;
    let at = after_the_end(asked);
    let failed = pass(&team.store, at, |_| async { Err(anyhow::anyhow!("busy")) }).await;
    assert_eq!(failed.unwrap(), Passed::default());
    assert_eq!(team.alerts().await.len(), 2);
    assert_eq!(Ends::new(&team).pass(at).await.expired, 1);
}

#[tokio::test]
async fn alerts_of_a_deleted_chat_go_also_when_they_came_after_it() {
    let team = team().await;
    let asked = now();
    team.ask("h1", asked).await;
    team.chat("operator_reviewable", "deleted").await;
    // The relay moved the rows after the deletion had cleared the chat's own.
    team.store.shared_forget_chat(CHAT).await.unwrap();
    let mut conn = team.store.app_pool.acquire().await.unwrap();
    let at = seconds(asked);
    help_alerts::put(&mut conn, CHAT, "olga", "h1", AGENT, "ana", at)
        .await
        .unwrap();
    drop(conn);
    let done = Ends::new(&team).pass(asked).await;
    assert_eq!(done.gone, 1);
    assert!(team.alerts().await.is_empty());
}

#[tokio::test]
async fn a_former_operator_is_not_reminded() {
    let team = team().await;
    team.device("oscar").await;
    let asked = now();
    team.ask("h1", asked).await;
    team.member("oscar", "member", false).await;
    assert_eq!(
        Ends::new(&team).pass(after_reminder(asked)).await.reminded,
        1
    );
    assert_eq!(reminders(&team).await, 0);
}

#[tokio::test]
async fn a_hidden_designer_chat_alerts_nobody() {
    let team = team().await;
    let ana = team.store.for_user("ana").await.unwrap();
    let hidden = json!({"id":"hidden","agent_id":AGENT,"status":"active","designer_hidden":true,
        "conversation_privacy":"private","created_at":1,"last_active_at":1});
    ana.put("session:hidden", &hidden).await.unwrap();
    let help = team.help("h1", "pending", now()).await;
    let mut tx = ana.pool.begin().await.unwrap();
    stage(&ana, &mut tx, "hidden", AGENT, &help, &["olga".to_owned()])
        .await
        .unwrap();
    tx.commit().await.unwrap();
    ana.relay_notifications().await.unwrap();
    assert!(team.alerts().await.is_empty());
}
