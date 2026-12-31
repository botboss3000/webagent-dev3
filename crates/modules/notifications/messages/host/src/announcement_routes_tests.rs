// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use crate::routes::tests::{admin, status, user};
use webagent_app_messages::fixtures::fixture;

#[tokio::test]
async fn administrators_send_and_only_the_recipients_read() {
    let f = fixture().await;
    let (ann, admin) = (user(&f.ann), admin());
    let news = NewAnnouncement {
        tier: None,
        subject: "Prices".into(),
        text: "From May".into(),
        reference: "r1".into(),
    };
    for refused in [
        send_in(&f.store, Some(&ann), &news).await,
        listed_in(&f.store, Some(&ann)).await,
    ] {
        assert_eq!(status(refused), Err(StatusCode::FORBIDDEN));
    }
    let sent = status(send_in(&f.store, Some(&admin), &news).await).unwrap();
    assert_eq!(sent["people"], 2);
    let number = sent["number"].as_i64().unwrap();

    let seen = status(mine_one_in(&f.store, Some(&ann), number).await).unwrap();
    assert_eq!(seen["text"], "From May");
    assert_eq!(
        (&seen["unread"], &seen["conversation"]),
        (&json!(true), &Value::Null)
    );
    assert!(!seen.to_string().contains("admin"), "{seen}");
    // The one who wrote it was sent none, and an unknown number answers the same.
    for refused in [
        mine_one_in(&f.store, Some(&admin), number).await,
        mine_one_in(&f.store, Some(&ann), number + 1).await,
    ] {
        assert_eq!(status(refused), Err(StatusCode::NOT_FOUND));
    }
    let list = status(listed_in(&f.store, Some(&admin)).await).unwrap();
    assert_eq!(list["announcements"][0]["read"], 0);
    let nobody = NewAnnouncement {
        tier: Some("gone".into()),
        reference: "r2".into(),
        ..news
    };
    assert_eq!(
        status(send_in(&f.store, Some(&admin), &nobody).await),
        Err(StatusCode::BAD_REQUEST)
    );
}
