//! The build auditor's chat stops when its release ends and may then judge the next version
//! (docs/build-audit/send-backs.md).
use super::*;
use crate::api::audit_watch::{resumable_chat, stop_auditor};

#[tokio::test]
async fn an_ended_auditor_stops_and_its_chat_takes_the_next_version() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let run = queued(&app, &sid).await;
    stop_auditor(&app, &sid).await.unwrap();
    assert_eq!(app.run(&run).await.unwrap()["status"], "cancelled");
    // The next message must not say that the user stopped the conversation.
    let note = app.store.get(&format!("session_stopped:{sid}")).await;
    assert!(note.unwrap().is_none());
    stop_auditor(&app, &sid).await.unwrap();
    let next = queued(&app, &sid).await;
    assert_ne!(next, run);
    assert_eq!(app.run(&next).await.unwrap()["status"], "queued");
    assert!(stop_auditor(&app, "not a chat").await.is_err());

    // A chat that is gone, or none named, means a new chat.
    for launch in [
        json!({}),
        json!({"resume_session_id": uuid(), "resume_model": "m"}),
    ] {
        assert_eq!(resumable_chat(&app, &launch).await.unwrap(), None);
    }
}
