// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;
use serde_json::json;
use std::net::IpAddr;

/// A real browser key: a fresh P-256 public key.
fn browser_key() -> Vec<u8> {
    use ring::agreement::{EphemeralPrivateKey, ECDH_P256};
    EphemeralPrivateKey::generate(&ECDH_P256, &ring::rand::SystemRandom::new())
        .unwrap()
        .compute_public_key()
        .unwrap()
        .as_ref()
        .to_vec()
}

fn subscription(endpoint: &str) -> Value {
    json!({
        "endpoint": endpoint,
        "keys": {
            "p256dh": URL_SAFE_NO_PAD.encode(browser_key()),
            "auth": URL_SAFE_NO_PAD.encode([9u8; 16]),
        },
    })
}

#[test]
fn only_the_fixed_push_services_are_allowed() {
    for (address, expected) in [
        ("https://fcm.googleapis.com/fcm/send/abc:def", "google"),
        ("https://jmt17.google.com/fcm/send/abc", "google"),
        (
            "https://updates.push.services.mozilla.com/wpush/v2/abc",
            "mozilla",
        ),
        ("https://web.push.apple.com/QAbc", "apple"),
        (
            "https://wns2-par02p.notify.windows.com/w/?token=abc",
            "microsoft",
        ),
    ] {
        assert_eq!(parse(&subscription(address)).unwrap().service, expected);
    }
    for address in [
        "https://fcm.googleapis.com.evil.example/fcm/send/abc",
        "https://evilfcm.googleapis.com/fcm/send/abc",
        "https://googleapis.com/fcm/send/abc",
        "https://push.apple.com/QAbc",
        "https://evil-push.apple.com/QAbc",
        "https://web.push.apple.com.evil.example/QAbc",
        "https://notify.windows.com/w/",
        "https://example.com/push",
    ] {
        assert_eq!(parse(&subscription(address)), Err(UNSUPPORTED), "{address}");
    }
}

#[test]
fn addresses_must_be_plain_https_on_port_443() {
    let with_user = concat!(
        "https://",
        "someone",
        "@",
        "fcm.googleapis.com/fcm/send/abc"
    );
    let with_secret = concat!(
        "https://",
        "someone",
        ":",
        "words",
        "@",
        "fcm.googleapis.com/fcm/send/abc"
    );
    let long = format!("https://fcm.googleapis.com/fcm/send/{}", "a".repeat(2048));
    // Short as sent, too long once parsed (each "é" becomes "%C3%A9").
    let grows = format!("https://fcm.googleapis.com/fcm/send/{}", "é".repeat(600));
    for address in [
        "http://fcm.googleapis.com/fcm/send/abc",
        "https://fcm.googleapis.com:8443/fcm/send/abc",
        "https://fcm.googleapis.com/fcm/send/abc#part",
        "https://142.250.180.10/fcm/send/abc",
        "https://[2a00:1450::1]/fcm/send/abc",
        "not an address",
        with_user,
        with_secret,
        &long,
        &grows,
    ] {
        assert_eq!(parse(&subscription(address)), Err(INVALID), "{address}");
    }
    assert!(parse(&json!({"keys": {}})).is_err());
}

#[test]
fn spellings_the_parser_makes_equal_are_one_device() {
    let plain = parse(&subscription("https://fcm.googleapis.com/fcm/send/abc")).unwrap();
    let spelled = parse(&subscription("https://FCM.googleapis.com:443/fcm/send/abc")).unwrap();
    assert_eq!(plain.endpoint, spelled.endpoint);
    assert_eq!(digest(&plain.endpoint), digest(&spelled.endpoint));
    assert_ne!(
        digest(&plain.endpoint),
        digest("https://fcm.googleapis.com/fcm/send/abd")
    );
    assert_eq!(plain.origin(), "https://fcm.googleapis.com");
    // A percent-encoded spelling stays apart: browsers send one form.
    let encoded = parse(&subscription("https://fcm.googleapis.com/fcm/send/ab%63")).unwrap();
    assert_ne!(encoded.endpoint, plain.endpoint);
}

#[test]
fn browser_keys_have_exact_sizes() {
    let with = |p256dh: Value, auth: Value| {
        parse(&json!({
            "endpoint": "https://fcm.googleapis.com/fcm/send/abc",
            "keys": {"p256dh": p256dh, "auth": auth},
        }))
    };
    let p256dh = json!(URL_SAFE_NO_PAD.encode(browser_key()));
    let auth = json!(URL_SAFE_NO_PAD.encode([9u8; 16]));
    assert!(with(p256dh.clone(), auth.clone()).is_ok());
    // Padded base64 is accepted too.
    assert!(with(
        json!(format!("{}=", p256dh.as_str().unwrap())),
        json!(format!("{}==", auth.as_str().unwrap()))
    )
    .is_ok());
    for size in [15, 17] {
        assert!(with(
            p256dh.clone(),
            json!(URL_SAFE_NO_PAD.encode(vec![9u8; size]))
        )
        .is_err());
    }
    let huge = "A".repeat(1_900_000);
    assert!(with(p256dh.clone(), json!(huge)).is_err());
    assert!(with(json!(huge), auth.clone()).is_err());
    // 65 bytes that start right but are no point on the curve.
    assert!(with(json!(URL_SAFE_NO_PAD.encode([4u8; 65])), auth.clone()).is_err());
    let mut wrong = [4u8; 65];
    wrong[0] = 3;
    assert!(with(json!(URL_SAFE_NO_PAD.encode(wrong)), auth.clone()).is_err());
    assert!(with(json!(URL_SAFE_NO_PAD.encode([4u8; 64])), auth.clone()).is_err());
    assert!(with(json!(42), auth).is_err());
}

#[test]
fn a_sealed_subscription_reads_back_and_is_checked_again() {
    let checked = parse(&subscription("https://web.push.apple.com/QAbc")).unwrap();
    let sealed = checked.sealed_value("Mozilla/5.0 (iPhone)");
    assert_eq!(sealed["user_agent"], "Mozilla/5.0 (iPhone)");
    assert_eq!(Subscription::from_sealed(&sealed).unwrap(), checked);
    let mut moved = sealed.clone();
    moved["endpoint"] = json!("https://example.com/push");
    assert_eq!(Subscription::from_sealed(&moved), Err(UNSUPPORTED));
}

#[test]
fn only_public_ipv4_lookup_answers_are_connected_to() {
    let at = |text: &str| std::net::SocketAddr::new(text.parse::<IpAddr>().unwrap(), 443);
    let public = at("142.250.180.10");
    assert_eq!(reachable(&[public]), [public]);
    assert!(reachable(&[]).is_empty());
    // An ordinary IPv6 address could be one of this server's own network.
    let ipv6 = at("2606:4700:4700::1111");
    assert_eq!(reachable(&[ipv6, public]), [public]);
    assert!(reachable(&[ipv6]).is_empty());
    for private in [
        "10.0.0.1",
        "127.0.0.1",
        "169.254.169.254",
        "::1",
        "::ffff:192.168.1.1",
    ] {
        assert!(reachable(&[at(private)]).is_empty(), "{private}");
        // Mixed answers are refused as a whole.
        assert!(reachable(&[public, at(private)]).is_empty(), "{private}");
    }
}
