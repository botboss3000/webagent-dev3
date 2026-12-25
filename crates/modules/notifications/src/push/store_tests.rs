// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;

struct Db {
    _root: tempfile::TempDir,
    pool: SqlitePool,
}

async fn db() -> Db {
    let root = tempfile::tempdir().unwrap();
    let pool = webagent_storage::pool::open_pool(&root.path().join("app.db"), true, false)
        .await
        .unwrap();
    schema(&pool).await.unwrap();
    schema(&pool).await.unwrap();
    for key in ["auth:a1", "auth:a2", "auth:b1"] {
        sign_in(&pool, key).await;
    }
    Db { _root: root, pool }
}

async fn sign_in(pool: &SqlitePool, key: &str) {
    sqlx::query("INSERT INTO docs(key,value) VALUES(?,x'00')")
        .bind(key)
        .execute(pool)
        .await
        .unwrap();
}

fn signed(key: &str) -> SignIn<'_> {
    SignIn {
        key,
        generation: "g1",
        epoch: Some(3),
        expires: 2_000,
    }
}

fn address<'a>(digest: &'a str, key_id: &'a str) -> Address<'a> {
    Address {
        digest,
        sealed: b"sealed",
        service: "google",
        key_id,
    }
}

async fn on(db: &Db, user: &str, id: &str, digest: &str, key: &str) -> TurnOn {
    on_at(db, user, id, digest, key, 100).await
}

/// Turn on at `now`, handing out the proof `p-<id>`.
async fn on_at(db: &Db, user: &str, id: &str, digest: &str, key: &str, now: i64) -> TurnOn {
    let mut tx = db.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let proof = format!("p-{id}");
    let answer = turn_on(
        &mut tx,
        user,
        id,
        address(digest, "k1"),
        &proof,
        signed(key),
        now,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    answer
}

/// Open the app as `user` in a browser that remembers `id`, holds the subscription at
/// `digest` made with `key_id`, and sends the proof `given`; a new proof would be `fresh`.
#[allow(clippy::too_many_arguments)]
async fn open_as(
    db: &Db,
    user: &str,
    id: Option<&str>,
    digest: Option<&str>,
    key_id: &str,
    given: Option<&str>,
    sign_in: &str,
    now: i64,
) -> Opened {
    let mut tx = db.pool.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let answer = opened(
        &mut tx,
        user,
        id,
        digest.map(|digest| address(digest, key_id)),
        Proof {
            given,
            fresh: "p-fresh",
        },
        "k1",
        signed(sign_in),
        now,
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    answer
}

fn on_again(id: &str) -> Opened {
    Opened::On {
        id: id.into(),
        issued: false,
    }
}

async fn device(db: &Db, id: &str) -> Device {
    get(&mut db.pool.acquire().await.unwrap(), id)
        .await
        .unwrap()
        .unwrap()
}

#[tokio::test]
async fn turning_on_writes_one_row_per_address_and_keeps_the_persons_row() {
    let db = db().await;
    assert_eq!(
        on(&db, "a", "d1", "x1", "auth:a1").await,
        TurnOn::On {
            id: "d1".into(),
            announce: true
        }
    );
    let first = device(&db, "d1").await;
    assert!(first.on);
    assert_eq!(first.auth_key, "auth:a1");
    assert_eq!(first.auth_epoch, Some(3));
    assert!(first.switches.needs_you);
    // The same person and address again: the same row, not announced, switches kept.
    assert!(set_switches(
        &db.pool,
        "a",
        "d1",
        Switches {
            needs_you: true,
            stopped: false,
            resumed: true,
            finished: false,
            scheduled: true,
        }
    )
    .await
    .unwrap());
    assert_eq!(
        on(&db, "a", "d2", "x1", "auth:a2").await,
        TurnOn::On {
            id: "d1".into(),
            announce: false
        }
    );
    let again = device(&db, "d1").await;
    assert_eq!(again.auth_key, "auth:a2");
    assert!(!again.switches.stopped && !again.switches.finished);
    assert_eq!(list(&db.pool, "a").await.unwrap().len(), 1);
}

#[tokio::test]
async fn another_person_at_the_same_address_ends_the_first_persons_device() {
    let db = db().await;
    on(&db, "a", "d1", "x1", "auth:a1").await;
    assert_eq!(
        on(&db, "b", "d2", "x1", "auth:b1").await,
        TurnOn::On {
            id: "d2".into(),
            announce: true
        }
    );
    // Kept, ended and without the address, so the first person's list says why it stopped.
    let first = device(&db, "d1").await;
    assert_eq!(
        (
            first.on,
            first.end_reason.as_deref(),
            first.address_digest.as_str()
        ),
        (false, Some("other_person"), "ended:d1")
    );
    assert_eq!(list(&db.pool, "a").await.unwrap().len(), 1);
    let holder = by_address(&mut db.pool.acquire().await.unwrap(), "x1")
        .await
        .unwrap()
        .unwrap();
    assert_eq!((holder.id.as_str(), holder.user_id.as_str()), ("d2", "b"));
}

#[tokio::test]
async fn a_refused_turn_on_changes_nothing() {
    let db = db().await;
    on(&db, "a", "d1", "x1", "auth:a1").await;
    // Another person at the same address with ten devices on, then a third without a sign-in
    // record: both refused (the helper commits anyway), and the first device stays on.
    for n in 0..MAX_DEVICES {
        on(&db, "b", &format!("b{n}"), &format!("y{n}"), "auth:b1").await;
    }
    assert_eq!(on(&db, "b", "b99", "x1", "auth:b1").await, TurnOn::TooMany);
    assert_eq!(
        on(&db, "c", "c1", "x1", "auth:missing").await,
        TurnOn::SignedOut
    );
    let first = device(&db, "d1").await;
    assert_eq!(
        (first.on, first.end_reason, first.address_digest.as_str()),
        (true, None, "x1")
    );
}

#[tokio::test]
async fn a_shared_browser_moves_between_people_without_losing_a_device() {
    let db = db().await;
    let open = |user: &'static str, id: Option<&'static str>| {
        let key = if user == "a" { "auth:a2" } else { "auth:b1" };
        let given = id.map(|id| format!("p-{id}"));
        let db = &db;
        async move { open_as(db, user, id, Some("x1"), "k1", given.as_deref(), key, 500).await }
    };
    on(&db, "a", "d1", "x1", "auth:a1").await;
    // B opens the app in A's browser: A's device ends, and B is not turned on without asking.
    assert_eq!(open("b", None).await, Opened::Other);
    let ended = device(&db, "d1").await;
    assert_eq!(ended.end_reason.as_deref(), Some("other_person"));
    assert_eq!(open("b", None).await, Opened::Stopped);
    assert!(matches!(
        on(&db, "b", "d2", "x1", "auth:b1").await,
        TurnOn::On { .. }
    ));
    // A comes back: B's device ends first, and at the next opening A's comes back on.
    assert_eq!(open("a", Some("d1")).await, Opened::Other);
    assert_eq!(open("a", Some("d1")).await, on_again("d1"));
    let (a, b) = (device(&db, "d1").await, device(&db, "d2").await);
    assert!(a.on && a.address_digest == "x1");
    assert_eq!(
        (b.on, b.end_reason.as_deref(), b.address_digest.as_str()),
        (false, Some("other_person"), "ended:d2")
    );
    assert_eq!(list(&db.pool, "b").await.unwrap().len(), 1);
}

#[tokio::test]
async fn nothing_is_written_without_the_sign_in_record() {
    let db = db().await;
    assert_eq!(
        on(&db, "a", "d1", "x1", "auth:missing").await,
        TurnOn::SignedOut
    );
    assert!(list(&db.pool, "a").await.unwrap().is_empty());
    on(&db, "a", "d1", "x1", "auth:a1").await;
    // A refresh under a missing record writes nothing either.
    let answer = open_as(
        &db,
        "a",
        Some("d1"),
        Some("x1"),
        "k1",
        Some("p-d1"),
        "auth:gone",
        200,
    )
    .await;
    assert_eq!(answer, Opened::SignedOut);
    assert_eq!(device(&db, "d1").await.opened_at, 100);
    // Someone whose sign-in is gone opens the app in that browser: nothing ends either.
    let answer = open_as(&db, "b", None, Some("x1"), "k1", None, "auth:gone", 300).await;
    assert_eq!(answer, Opened::SignedOut);
    assert!(device(&db, "d1").await.on);
}

#[tokio::test]
async fn ten_devices_at_most() {
    let db = db().await;
    for n in 0..MAX_DEVICES {
        assert!(matches!(
            on(&db, "a", &format!("d{n}"), &format!("x{n}"), "auth:a1").await,
            TurnOn::On { .. }
        ));
    }
    assert_eq!(on(&db, "a", "d99", "x99", "auth:a1").await, TurnOn::TooMany);
    assert!(remove(&db.pool, "a", "d0", 300).await.unwrap());
    assert!(matches!(
        on(&db, "a", "d99", "x99", "auth:a1").await,
        TurnOn::On { .. }
    ));
}

#[tokio::test]
async fn deleting_a_sign_in_ends_its_devices_only() {
    let db = db().await;
    on(&db, "a", "d1", "x1", "auth:a1").await;
    on(&db, "a", "d2", "x2", "auth:a2").await;
    let mut tx = db.pool.begin().await.unwrap();
    assert_eq!(
        end_sign_in(&mut tx, "auth:a1", End::Revoked).await.unwrap(),
        1
    );
    tx.commit().await.unwrap();
    let ended = device(&db, "d1").await;
    assert!(!ended.on);
    assert_eq!(ended.end_reason.as_deref(), Some("revoked"));
    assert!(device(&db, "d2").await.on);
}

#[tokio::test]
async fn opening_the_app_brings_the_persons_device_back_and_ends_anothers() {
    let db = db().await;
    on(&db, "a", "d1", "x1", "auth:a1").await;
    let open = |user: &'static str, id: Option<&'static str>, digest: Option<&'static str>, key| {
        let sign_in = if user == "a" { "auth:a2" } else { "auth:b1" };
        let db = &db;
        async move { open_as(db, user, id, digest, key, Some("p-d1"), sign_in, 500).await }
    };
    let mut tx = db.pool.begin().await.unwrap();
    end_sign_in(&mut tx, "auth:a1", End::SignedOut)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    // Signed in again, subscribed again with a new address and the proof: the same row comes
    // back. Without the proof the address does not move (see the proof test).
    assert_eq!(
        open("a", Some("d1"), Some("x2"), "k1").await,
        on_again("d1")
    );
    let back = device(&db, "d1").await;
    assert!(back.on && back.end_reason.is_none());
    assert_eq!(
        (
            back.address_digest.as_str(),
            back.auth_key.as_str(),
            back.opened_at
        ),
        ("x2", "auth:a2", 500)
    );
    // A subscription made with an older key is renewed first.
    assert_eq!(
        open("a", Some("d1"), Some("x2"), "k0").await,
        Opened::Resubscribe {
            id: "d1".into(),
            issued: false
        }
    );
    // Another person opens the app in this browser: the device ends, nothing is turned on.
    assert_eq!(open("b", Some("d1"), Some("x2"), "k1").await, Opened::Other);
    let other = device(&db, "d1").await;
    assert_eq!(
        (other.on, other.end_reason.as_deref()),
        (false, Some("other_person"))
    );
    // Removed devices never come back by themselves; unknown ones are stopped.
    assert_eq!(
        open("a", Some("d1"), Some("x2"), "k1").await,
        on_again("d1")
    );
    assert!(remove(&db.pool, "a", "d1", 600).await.unwrap());
    assert_eq!(
        open("a", Some("d1"), Some("x2"), "k1").await,
        Opened::Stopped
    );
    assert_eq!(open("a", None, Some("x9"), "k1").await, Opened::Stopped);
    assert!(list(&db.pool, "a").await.unwrap().is_empty());
}

#[tokio::test]
async fn a_browser_without_a_subscription_ends_its_device() {
    let db = db().await;
    on(&db, "a", "d1", "x1", "auth:a1").await;
    let answer = open_as(&db, "a", Some("d1"), None, "k1", None, "auth:a1", 200).await;
    assert_eq!(answer, Opened::Stopped);
    assert_eq!(device(&db, "d1").await.end_reason.as_deref(), Some("gone"));
}

#[tokio::test]
async fn stopping_by_address_reports_whether_it_was_on() {
    let db = db().await;
    on(&db, "a", "d1", "x1", "auth:a1").await;
    assert!(stop(&db.pool, "x1", End::Left, 300).await.unwrap());
    assert!(!stop(&db.pool, "x1", End::Left, 301).await.unwrap());
    assert!(!stop(&db.pool, "nothing", End::SignedOut, 302)
        .await
        .unwrap());
    assert_eq!(device(&db, "d1").await.end_reason.as_deref(), Some("left"));
}

#[tokio::test]
async fn only_the_owner_changes_or_removes_a_device() {
    let db = db().await;
    on(&db, "a", "d1", "x1", "auth:a1").await;
    let off = Switches {
        needs_you: false,
        stopped: false,
        resumed: false,
        finished: false,
        scheduled: false,
    };
    assert!(!set_switches(&db.pool, "b", "d1", off).await.unwrap());
    assert!(!remove(&db.pool, "b", "d1", 300).await.unwrap());
    assert!(device(&db, "d1").await.switches.needs_you);
    assert!(remove(&db.pool, "a", "d1", 300).await.unwrap());
    assert!(!remove(&db.pool, "a", "d1", 301).await.unwrap());
}

#[tokio::test]
async fn a_send_result_is_recorded_without_content() {
    let db = db().await;
    on(&db, "a", "d1", "x1", "auth:a1").await;
    let mut conn = db.pool.acquire().await.unwrap();
    record(&mut conn, "d1", Some("refused"), 300).await.unwrap();
    assert_eq!(
        device(&db, "d1").await.last_result.as_deref(),
        Some("refused")
    );
    record(&mut conn, "d1", None, 301).await.unwrap();
    drop(conn);
    let sent = device(&db, "d1").await;
    assert_eq!((sent.sent_at, sent.last_result), (Some(301), None));
}

#[tokio::test]
async fn a_new_address_needs_the_proof_handed_out_at_turn_on() {
    let db = db().await;
    on(&db, "a", "d1", "x1", "auth:a1").await;
    assert_eq!(device(&db, "d1").await.proof, "p-d1");
    // Another sign-in of the same person that knows only the id: nothing moves.
    for given in [None, Some("p-wrong"), Some("p-d")] {
        assert_eq!(
            open_as(
                &db,
                "a",
                Some("d1"),
                Some("x2"),
                "k1",
                given,
                "auth:a2",
                200
            )
            .await,
            Opened::Stopped,
            "{given:?}"
        );
        let kept = device(&db, "d1").await;
        assert_eq!(
            (
                kept.on,
                kept.address_digest.as_str(),
                kept.auth_key.as_str()
            ),
            (true, "x1", "auth:a1")
        );
    }
    // The browser it was turned on in moves it.
    assert_eq!(
        open_as(
            &db,
            "a",
            Some("d1"),
            Some("x2"),
            "k1",
            Some("p-d1"),
            "auth:a2",
            300
        )
        .await,
        on_again("d1")
    );
    let moved = device(&db, "d1").await;
    assert_eq!(
        (moved.address_digest.as_str(), moved.proof.as_str()),
        ("x2", "p-d1")
    );
}

#[tokio::test]
async fn holding_the_current_address_hands_out_a_new_proof() {
    let db = db().await;
    on(&db, "a", "d1", "x1", "auth:a1").await;
    assert_eq!(
        open_as(&db, "a", Some("d1"), Some("x1"), "k1", None, "auth:a1", 200).await,
        Opened::On {
            id: "d1".into(),
            issued: true
        }
    );
    assert_eq!(device(&db, "d1").await.proof, "p-fresh");
    // Found by the address alone, and renewed with an older key: handed out as well.
    sqlx::query("UPDATE push_device SET proof='p-d1' WHERE id='d1'")
        .execute(&db.pool)
        .await
        .unwrap();
    assert_eq!(
        open_as(&db, "a", None, Some("x1"), "k0", None, "auth:a1", 250).await,
        Opened::Resubscribe {
            id: "d1".into(),
            issued: true
        }
    );
    // The new value moves it.
    assert_eq!(
        open_as(
            &db,
            "a",
            Some("d1"),
            Some("x3"),
            "k1",
            Some("p-fresh"),
            "auth:a1",
            300
        )
        .await,
        on_again("d1")
    );
    assert_eq!(device(&db, "d1").await.address_digest, "x3");
}

#[tokio::test]
async fn a_removed_device_stays_removed_whichever_device_the_browser_names() {
    let db = db().await;
    on(&db, "a", "d1", "x1", "auth:a1").await;
    on(&db, "a", "d2", "x2", "auth:a1").await;
    assert!(remove(&db.pool, "a", "d1", 150).await.unwrap());
    // The removed device's subscription, sent with another device's id and proof.
    assert_eq!(
        open_as(
            &db,
            "a",
            Some("d2"),
            Some("x1"),
            "k1",
            Some("p-d2"),
            "auth:a1",
            200
        )
        .await,
        Opened::Stopped
    );
    let removed = device(&db, "d1").await;
    assert!(removed.removed() && removed.address_digest == "x1");
    let other = device(&db, "d2").await;
    assert_eq!((other.on, other.address_digest.as_str()), (true, "x2"));
}

#[tokio::test]
async fn turning_on_again_announces_a_removed_revoked_or_changed_device() {
    let db = db().await;
    on_at(&db, "a", "d1", "x1", "auth:a1", 100).await;
    // Ended by a sign-out: on again quietly, with its date.
    let mut tx = db.pool.begin().await.unwrap();
    end_sign_in(&mut tx, "auth:a1", End::SignedOut)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        on_at(&db, "a", "dx", "x1", "auth:a2", 200).await,
        TurnOn::On {
            id: "d1".into(),
            announce: false
        }
    );
    assert_eq!(device(&db, "d1").await.created_at, 100);
    // Removed, revoked or ended by an account change: announced and dated anew.
    let mut at = 300;
    for end_as in [End::Removed, End::Revoked, End::AccountChanged] {
        let mut conn = db.pool.acquire().await.unwrap();
        assert!(end(&mut conn, "d1", end_as, at).await.unwrap());
        drop(conn);
        at += 100;
        assert_eq!(
            on_at(&db, "a", "dx", "x1", "auth:a2", at).await,
            TurnOn::On {
                id: "d1".into(),
                announce: true
            },
            "{end_as:?}"
        );
        let back = device(&db, "d1").await;
        assert_eq!((back.on, back.created_at), (true, at), "{end_as:?}");
    }
}

#[tokio::test]
async fn a_device_id_alone_ends_nothing_of_another_person() {
    let db = db().await;
    on(&db, "a", "d1", "x1", "auth:a1").await;
    // B copied A's device id but sends another subscription, or none.
    assert_eq!(
        open_as(&db, "b", Some("d1"), Some("x9"), "k1", None, "auth:b1", 200).await,
        Opened::Stopped
    );
    assert_eq!(
        open_as(&db, "b", Some("d1"), None, "k1", None, "auth:b1", 201).await,
        Opened::Stopped
    );
    assert!(device(&db, "d1").await.on);
    // With A's subscription it ends: B is using that browser now.
    assert_eq!(
        open_as(&db, "b", None, Some("x1"), "k1", None, "auth:b1", 202).await,
        Opened::Other
    );
    assert!(!device(&db, "d1").await.on);
}

/// #743: removing a device while another writer is busy waits for it instead of failing at once
/// with "database is locked".
#[tokio::test]
async fn removing_a_device_waits_for_another_writer() {
    let db = db().await;
    on(&db, "a", "d1", "x1", "auth:a1").await;
    let other = webagent_storage::pool::open_pool(&db._root.path().join("app.db"), true, false)
        .await
        .unwrap();
    let mut busy = other.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("INSERT INTO docs(key,value) VALUES('busy',x'00')")
        .execute(&mut *busy)
        .await
        .unwrap();
    let release = async {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        busy.commit().await.unwrap();
    };
    let (removed, ()) = tokio::join!(remove(&db.pool, "a", "d1", 300), release);
    assert!(removed.unwrap());
    assert!(list(&db.pool, "a").await.unwrap().is_empty());
}
