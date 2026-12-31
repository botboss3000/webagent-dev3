//! The connection's writes: the three clocks, the confirmed position and the switches.
use super::*;
use crate::storage::integration_tests::Fixture;

const NOW: i64 = 1_798_275_600;
const DAY: i64 = 86_400;

fn settings(on: bool) -> Config {
    let mut config = Config::parse(b"{}").unwrap();
    if on {
        config.socket_path = Some("/runtime/billing/billing.sock".into());
        config.service_uid = Some(998);
    }
    config
}

fn state(state: State) -> Heard {
    Heard {
        state: Some((state, None)),
        charging_since: Some(Some(5)),
        prices_revision: Some(4),
    }
}

/// Connected and charging since a while.
async fn connected() -> Fixture {
    let f = Fixture::new().await;
    follow(&f.app, &settings(true), NOW - DAY).await.unwrap();
    greeted(
        &f.app,
        &f.accounts,
        "b_1",
        &state(State::Charging),
        NOW - DAY,
    )
    .await
    .unwrap();
    f
}

/// A billable call at `seq` that finished at `at`.
async fn call(f: &Fixture, seq: i64, at: i64) {
    sqlx::query(
        "INSERT INTO catalog_calls(seq,call_id,owner_id,agent_id,requester_id,entry_id,model,kind,
            input,cached_input,cache_write,output,outcome,estimated,cost_micros,billable,
            started_at,finished_at)
        VALUES(?,?,'alice','a','alice','e','m','reply',1,0,0,1,'completed',0,NULL,1,?,?)",
    )
    .bind(seq)
    .bind(format!("c_{seq}"))
    .bind(at)
    .bind(at)
    .execute(&f.app)
    .await
    .unwrap();
}

async fn clock(f: &Fixture) -> Option<i64> {
    let standing = standing(&f.app).await.unwrap();
    clock_start(&f.app, &standing).await.unwrap()
}

#[tokio::test]
async fn an_installation_that_never_connected_has_no_clock() {
    let f = Fixture::new().await;
    follow(&f.app, &settings(true), NOW).await.unwrap();
    lost(&f.app, NOW).await.unwrap();
    let standing = standing(&f.app).await.unwrap();
    assert_eq!(standing.link.situation(), Situation::OffNever);
    assert_eq!(standing.link.lost_at, None);
    assert_eq!(clock(&f).await, None);
    assert_eq!(confirmed(&f.app)().await.unwrap(), None);
}

#[tokio::test]
async fn an_outage_keeps_its_beginning_until_a_greeting() {
    let f = connected().await;
    assert_eq!(clock(&f).await, None);
    lost(&f.app, NOW).await.unwrap();
    // The API starts again during the outage.
    lost(&f.app, NOW + 500).await.unwrap();
    follow(&f.app, &settings(true), NOW + 500).await.unwrap();
    assert_eq!(clock(&f).await, Some(NOW));
    greeted(
        &f.app,
        &f.accounts,
        "b_1",
        &state(State::Charging),
        NOW + 900,
    )
    .await
    .unwrap();
    assert_eq!(clock(&f).await, None);
    assert_eq!(confirmed(&f.app)().await.unwrap(), Some(0));
}

#[tokio::test]
async fn switching_off_and_on_starts_every_clock_now() {
    let f = connected().await;
    call(&f, 1, NOW - DAY).await;
    remember(&f.app, &state(State::CheckNeeded), NOW - DAY)
        .await
        .unwrap();
    lost(&f.app, NOW - DAY).await.unwrap();
    let mut db = f.app.acquire().await.unwrap();
    set_alerted(&mut db, true).await.unwrap();
    drop(db);
    assert!(set_offers(&f.app, "{}").await.unwrap());

    follow(&f.app, &settings(false), NOW).await.unwrap();
    let off = standing(&f.app).await.unwrap();
    assert_eq!(off.link.situation(), Situation::OffNow);
    assert!(!off.link.billable() && !off.alerted);
    assert_eq!((off.link.lost_at, off.link.check_needed_at), (None, None));
    assert_eq!(offers(&f.app).await.unwrap(), None);
    // Ending the old connection afterwards starts nothing.
    lost(&f.app, NOW).await.unwrap();
    assert_eq!(standing(&f.app).await.unwrap().link.lost_at, None);
    assert_eq!(confirmed(&f.app)().await.unwrap(), None);

    follow(&f.app, &settings(true), NOW + DAY).await.unwrap();
    let on = standing(&f.app).await.unwrap();
    assert_eq!(on.link.lost_at, Some(NOW + DAY));
    assert_eq!(on.link.check_needed_at, Some(NOW + DAY));
    assert_eq!(clock(&f).await, Some(NOW + DAY));
    // Reached: the call from before counts from the moment of switching on.
    greeted(
        &f.app,
        &f.accounts,
        "b_1",
        &state(State::Charging),
        NOW + DAY + 60,
    )
    .await
    .unwrap();
    assert_eq!(clock(&f).await, Some(NOW + DAY));
}

#[tokio::test]
async fn a_position_moves_with_its_call_and_a_restore_starts_over_without_an_old_clock() {
    let f = connected().await;
    for (seq, at) in [(1, NOW - 3_600), (2, NOW - 60), (3, NOW - 30)] {
        call(&f, seq, at).await;
    }
    assert_eq!(clock(&f).await, Some(NOW - 3_600));
    assert!(confirm(&f.app, 2, Some("c_2"), NOW).await.unwrap());
    assert_eq!(clock(&f).await, Some(NOW - 30));
    assert_eq!(confirmed(&f.app)().await.unwrap(), Some(2));

    // Another call under that number: a database was restored. The oldest call is unconfirmed
    // again, but counts from the clock that was running.
    assert!(!confirm(&f.app, 2, Some("c_other"), NOW).await.unwrap());
    let back = standing(&f.app).await.unwrap();
    assert_eq!((back.link.read_seq, back.read_call_id), (0, None));
    assert_eq!(clock(&f).await, Some(NOW - 30));

    // With everything read, it counts from now, also after more greetings.
    assert!(confirm(&f.app, 3, Some("c_3"), NOW).await.unwrap());
    assert_eq!(clock(&f).await, None);
    greeted(&f.app, &f.accounts, "b_2", &state(State::Charging), NOW + 5)
        .await
        .unwrap();
    assert_eq!(clock(&f).await, Some(NOW + 5));
    lost(&f.app, NOW + 100).await.unwrap();
    greeted(
        &f.app,
        &f.accounts,
        "b_3",
        &state(State::Charging),
        NOW + 200,
    )
    .await
    .unwrap();
    assert_eq!(clock(&f).await, Some(NOW + 5));
}

#[tokio::test]
async fn answers_are_remembered_and_the_revision_only_rises() {
    let f = connected().await;
    assert!(set_switch(&f.app, "alice", false, "used_up", NOW)
        .await
        .unwrap());
    assert!(!set_switch(&f.app, "alice", false, "used_up", NOW + 1)
        .await
        .unwrap());
    let older = Heard {
        prices_revision: Some(3),
        ..Heard::default()
    };
    remember(&f.app, &older, NOW).await.unwrap();
    let kept = standing(&f.app).await.unwrap();
    assert_eq!((kept.prices_revision, kept.charging_since), (4, Some(5)));
    assert_eq!(kept.link.state, Some(State::Charging));

    // `check_needed` keeps the switches and its first moment; `waiting` drops the switches.
    for at in [NOW, NOW + 50] {
        remember(&f.app, &state(State::CheckNeeded), at)
            .await
            .unwrap();
    }
    assert_eq!(clock(&f).await, Some(NOW));
    let switches = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM billing_catalog_access")
            .fetch_one(&f.app)
            .await
            .unwrap()
    };
    assert_eq!(switches().await, 1);
    remember(&f.app, &state(State::Waiting), NOW).await.unwrap();
    assert_eq!((switches().await, clock(&f).await), (0, None));

    // Another billing program: its own numbers count.
    let new = Heard {
        prices_revision: Some(1),
        charging_since: Some(None),
        ..state(State::Waiting)
    };
    greeted(&f.app, &f.accounts, "b_9", &new, NOW)
        .await
        .unwrap();
    let other = standing(&f.app).await.unwrap();
    assert_eq!((other.prices_revision, other.charging_since), (1, None));
}

#[tokio::test]
async fn a_handled_reference_is_kept_400_days() {
    let f = Fixture::new().await;
    let mut db = f.app.acquire().await.unwrap();
    handled(&mut db, "r:1", "k", "alice", "d1", NOW)
        .await
        .unwrap();
    for (digest, found) in [("d1", Reference::Same), ("d2", Reference::Other)] {
        assert_eq!(reference(&mut db, "r:1", digest).await.unwrap(), found);
    }
    handled(&mut db, "r:2", "k", "", "", NOW + 401 * DAY)
        .await
        .unwrap();
    assert_eq!(
        reference(&mut db, "r:1", "d1").await.unwrap(),
        Reference::New
    );
}

/// The app stops, or a write fails, between the two writes of the first greeting: changes are kept
/// already although no connection is stored, so none made after billing's answer is missing.
#[tokio::test]
async fn changes_are_kept_before_the_first_connection_is_stored() {
    let f = Fixture::new().await;
    follow(&f.app, &settings(true), NOW).await.unwrap();
    let kept = || async {
        sqlx::query_scalar::<_, bool>("SELECT kept FROM tier_change_counter")
            .fetch_one(&f.accounts)
            .await
            .unwrap()
    };
    assert!(!kept().await);
    sqlx::raw_sql(
        "CREATE TRIGGER stop BEFORE UPDATE OF billing_id ON billing_link
        BEGIN SELECT RAISE(ABORT,'stopped'); END;",
    )
    .execute(&f.app)
    .await
    .unwrap();
    let heard = state(State::Waiting);
    assert!(greeted(&f.app, &f.accounts, "b_1", &heard, NOW)
        .await
        .is_err());
    let link = standing(&f.app).await.unwrap().link;
    assert_eq!(link.first_connected_at, None);
    assert!(kept().await);
    sqlx::raw_sql("DROP TRIGGER stop")
        .execute(&f.app)
        .await
        .unwrap();
    greeted(&f.app, &f.accounts, "b_1", &heard, NOW + 1)
        .await
        .unwrap();
    let link = standing(&f.app).await.unwrap().link;
    assert_eq!(link.first_connected_at, Some(NOW + 1));
}
