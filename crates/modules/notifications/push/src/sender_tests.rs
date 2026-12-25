// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use serde_json::json;

fn job(kind: &str) -> Job {
    Job {
        id: 1,
        device_id: "d1".into(),
        service: "google".into(),
        event_id: "owner:run:r:push:failed:2".into(),
        kind: kind.into(),
        urgent: false,
        place: "chat:s".into(),
        person: "p".into(),
        owner_user: Some("owner".into()),
        session_id: Some("s".into()),
        run_id: Some("r".into()),
        event_at: 1_000,
        expires_at: 2_000,
        due_at: 1_060,
        attempts: 1,
    }
}

#[test]
fn an_unlisted_chat_never_notifies() {
    for hidden in [
        json!({"designer_hidden": "UNLISTED"}),
        json!({"designer_hidden": true}),
    ] {
        assert!(unlisted(&hidden), "{hidden}");
    }
    for listed in [
        json!({}),
        json!({"designer_hidden": null}),
        json!({"designer_hidden": false}),
    ] {
        assert!(!unlisted(&listed), "{listed}");
    }
}

#[test]
fn an_event_is_still_true_only_with_the_same_key() {
    let failed = json!({"id":"r","status":"failed","lease_epoch":2});
    assert!(still_true(
        Kind::Stopped,
        &failed,
        "owner",
        "owner:run:r:push:failed:2"
    ));
    // Resumed and failed again: another epoch, another event.
    let again = json!({"id":"r","status":"failed","lease_epoch":3});
    assert!(!still_true(
        Kind::Stopped,
        &again,
        "owner",
        "owner:run:r:push:failed:2"
    ));
    let decided = json!({"id":"r","status":"running"});
    assert!(!still_true(
        Kind::Approval,
        &decided,
        "owner",
        "owner:run:r:push:approval:c"
    ));
    // Continued: still running, and no new limit wait began.
    let running = json!({"id":"r","status":"running","push_resumed":1});
    assert!(still_true(Kind::Resumed, &running, "owner", "x"));
    let waiting = json!({"id":"r","status":"queued","limit_wait":2});
    assert!(!still_true(Kind::Resumed, &waiting, "owner", "x"));
    let done = json!({"id":"r","status":"completed"});
    assert!(!still_true(Kind::Resumed, &done, "owner", "x"));
}

#[test]
fn three_different_failing_jobs_pause_a_service_longer_each_time() {
    let mut health = Health::default();
    health.failed(1, 100);
    health.failed(1, 100);
    health.failed(2, 100);
    assert_eq!(health.paused_until, 0, "one job failing twice counts once");
    health.failed(3, 100);
    assert_eq!(health.paused_until, 160);
    for job in 4..7 {
        health.failed(job, 200);
    }
    assert_eq!(health.paused_until, 500);
    for job in 7..13 {
        health.failed(job, 1_000);
    }
    assert_eq!(health.paused_until, 1_900);
    health.delivered();
    for job in 13..16 {
        health.failed(job, 2_000);
    }
    assert_eq!(health.paused_until, 2_060);
}

#[test]
fn failed_posts_wait_longer_each_time() {
    let mut failing = job("push.stopped");
    let waits: Vec<i64> = (1..=7)
        .map(|attempts| {
            failing.attempts = attempts;
            backoff(&failing, 0)
        })
        .collect();
    assert_eq!(waits, vec![60, 300, 900, 1800, 3600, 3600, 3600]);
}

fn body_of(step: Step) -> String {
    match step {
        Step::Send(outgoing) => {
            assert_eq!(outgoing.title, APP_NAME);
            assert!(outgoing.chat.is_none() && outgoing.silent);
            outgoing.body
        }
        Step::Drop(word) => format!("dropped {word}"),
        Step::Later(_) => "later".into(),
    }
}

fn a_device(on: bool) -> Device {
    Device {
        id: "d1".into(),
        user_id: "p".into(),
        service: "google".into(),
        address_digest: "x".into(),
        sealed: Vec::new(),
        key_id: "k".into(),
        proof: "p".into(),
        on,
        end_reason: None,
        ended_at: None,
        generation: "g".into(),
        auth_epoch: None,
        auth_key: "auth:x".into(),
        auth_expires: 0,
        switches: store::Switches {
            needs_you: true,
            stopped: true,
            resumed: true,
            finished: true,
            scheduled: true,
        },
        created_at: 0,
        opened_at: 0,
        sent_at: None,
        last_result: None,
    }
}

#[test]
fn messages_about_the_device_reach_it_even_after_it_ended() {
    let mut ending = job(jobs::ENDING);
    assert_eq!(
        body_of(device_step(&ending, &a_device(false), 1_000)),
        "Notifications are off on this device."
    );
    ending.place = "device".into();
    assert!(body_of(device_step(&ending, &a_device(false), 1_000))
        .starts_with("Notifications stopped here."));
    let call = job(jobs::LAST_CALL);
    assert_eq!(
        body_of(device_step(&call, &a_device(true), 1_000)),
        "Open WebAgent on this device to keep notifications."
    );
    assert_eq!(
        body_of(device_step(&call, &a_device(false), 1_000)),
        "dropped device"
    );
    assert_eq!(
        body_of(device_step(&call, &a_device(true), 2_000)),
        "dropped late"
    );
}

#[test]
fn chat_rows_give_their_text() {
    assert_eq!(row_text(&json!({"content": "Hello"})), "Hello");
    assert_eq!(row_text(&json!({"content": {"text": "Hi"}})), "Hi");
    assert_eq!(row_text(&json!({})), "");
}
