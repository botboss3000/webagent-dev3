// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use ring::agreement::{EphemeralPrivateKey, ECDH_P256};
use ring::rand::SystemRandom;

fn message<'a>(title: &'a str, body: &'a str) -> Message<'a> {
    Message {
        title,
        body,
        navigate: "https://app.example/app?session_id=s1&from=push",
        place: "needs:s1",
        event: "run:r1:push:approval:a1",
        chat: Some("s1"),
        page: None,
        silent: false,
        urgent: true,
        ttl: 600,
        closed: &[],
        buttons: &[],
        asks: &Value::Null,
    }
}

#[test]
fn the_text_is_declarative_short_and_absolute() {
    let long = "x".repeat(5000);
    let payload = payload(&message(&long, &long));
    assert_eq!(payload["web_push"], 8030);
    assert_eq!(payload["v"], 1);
    assert_eq!(payload["event"], "run:r1:push:approval:a1");
    assert_eq!(payload["chat"], "s1");
    assert_eq!(payload["closed"], json!([]));
    let notification = &payload["notification"];
    assert!(notification["navigate"]
        .as_str()
        .unwrap()
        .starts_with("https://"));
    assert_eq!(notification["tag"], "needs:s1");
    assert_eq!(notification["title"].as_str().unwrap().chars().count(), 80);
    assert_eq!(notification["body"].as_str().unwrap().chars().count(), 160);
    assert!(notification.get("mutable").is_none());
    assert!(serde_json::to_vec(&payload).unwrap().len() < 2048);
    let mut device = message("Example", "Notifications are on.");
    device.chat = None;
    assert!(payload_has_no_chat(&super::payload(&device)));
}

fn payload_has_no_chat(payload: &Value) -> bool {
    payload.get("chat").is_none()
}

#[test]
fn a_topic_is_32_safe_characters_per_device_and_place() {
    let topic = topic("d1", "needs:s1");
    assert_eq!(topic.len(), 32);
    assert!(topic
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
    assert_eq!(super::topic("d1", "needs:s1"), topic);
    assert_ne!(super::topic("d1", "chat:s1"), topic);
    assert_ne!(super::topic("d2", "needs:s1"), topic);
}

#[test]
fn the_request_carries_a_fixed_length_encrypted_body_and_its_headers() {
    let receiver = EphemeralPrivateKey::generate(&ECDH_P256, &SystemRandom::new()).unwrap();
    let p256dh = receiver.compute_public_key().unwrap();
    let to = crate::address::parse(&json!({
        "endpoint": "https://fcm.googleapis.com/fcm/send/abc",
        "keys": {
            "p256dh": URL_SAFE_NO_PAD.encode(p256dh.as_ref()),
            "auth": URL_SAFE_NO_PAD.encode([5u8; 16]),
        },
    }))
    .unwrap();
    let key = crate::keys::unstored();
    let message = message("A chat", "Needs your approval: Send email.");
    let request = request(
        &reqwest::Client::new(),
        &to,
        "d1",
        &key,
        "https://app.example",
        &message,
        1_000,
    )
    .unwrap();
    let headers = request.headers();
    assert_eq!(headers["content-encoding"], "aes128gcm");
    assert_eq!(headers["ttl"], "600");
    assert_eq!(headers["urgency"], "high");
    assert_eq!(headers["topic"], topic("d1", "needs:s1").as_str());
    let authorization = headers["authorization"].to_str().unwrap();
    assert!(authorization.starts_with("vapid t="));
    assert!(authorization.ends_with(&format!(", k={}", key.public())));
    assert!(headers.get("transfer-encoding").is_none());
    let text_len = serde_json::to_vec(&payload(&message)).unwrap().len();
    let body = request.body().unwrap().as_bytes().unwrap();
    assert_eq!(body.len(), 86 + text_len + 1 + 16);
    assert_eq!(
        request.url().as_str(),
        "https://fcm.googleapis.com/fcm/send/abc"
    );
}
