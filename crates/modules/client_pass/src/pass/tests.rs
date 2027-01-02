#![allow(clippy::unwrap_used)]
use super::*;
use crate::Limits;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde_json::json;
use webagent_platform::secret::SecretBytes;

const NOW: u64 = 1_800_000_000;

fn key() -> Key {
    Key::generate("site-a").unwrap()
}

fn header(key: &Key) -> Value {
    json!({"alg": "HS256", "typ": "JWT", "kid": key.id()})
}

fn claims() -> Value {
    json!({"sub": "customer-7", "aud": "site-a", "iat": NOW, "exp": NOW + 300})
}

/// `claims()` with `field` set to `value`.
fn with(field: &str, value: Value) -> Value {
    let mut claims = claims();
    claims[field] = value;
    claims
}

/// `claims()` without `field`.
fn without(field: &str) -> Value {
    let mut claims = claims();
    claims.as_object_mut().unwrap().remove(field);
    claims
}

/// A pass over the exact texts `header` and `claims`, signed by `key` with `algorithm`.
fn sign_text(key: &Key, algorithm: hmac::Algorithm, header: &str, claims: &str) -> String {
    let signed = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header),
        URL_SAFE_NO_PAD.encode(claims)
    );
    let secret = hmac::Key::new(algorithm, key.secret().expose());
    let signature = hmac::sign(&secret, signed.as_bytes());
    format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature))
}

fn sign(key: &Key, claims: &Value) -> String {
    sign_text(
        key,
        hmac::HMAC_SHA256,
        &header(key).to_string(),
        &claims.to_string(),
    )
}

fn limits() -> ValidLimits {
    Limits::default().validate().unwrap()
}

fn checked(key: &Key, pass: &str) -> Result<Person, Refusal> {
    check(pass, key, &limits(), NOW)
}

/// The refusal of a well-signed pass with these claims.
fn refusal(claims: &Value) -> Option<Refusal> {
    let key = key();
    checked(&key, &sign(&key, claims)).err()
}

#[test]
fn a_good_pass_names_the_person() {
    let key = key();
    let mut claims = claims();
    claims["name"] = json!(" Dana Reed ");
    claims["email"] = json!("dana@example.test");
    let pass = sign(&key, &claims);
    assert_eq!(key_id(&pass).as_deref(), Ok(key.id()));
    let person = checked(&key, &pass).unwrap();
    assert_eq!(person.subject, "customer-7");
    assert_eq!(person.name.as_deref(), Some("Dana Reed"));
    assert_eq!(person.email.as_deref(), Some("dana@example.test"));
}

/// The secret text itself is the HMAC key, as the usual libraries use it. The expected signature
/// was made with Python's `hmac`, not with this crate.
#[test]
fn a_pass_signed_elsewhere_is_accepted() {
    let secret = concat!("AAECAwQFBgcICQoLDA0O", "DxAREhMUFRYXGBkaGxwdHh8");
    let key = Key::from_stored(
        "AAECAwQFBgcICQoL".into(),
        "site-a".into(),
        SecretBytes::new(secret.as_bytes().to_vec()),
    )
    .unwrap();
    let pass = [
        "eyJhbGciOiAiSFMyNTYiLCAidHlwIjogIkpXVCIsICJraWQiOiAiQUFFQ0F3UUZCZ2NJQ1FvTCJ9",
        "eyJzdWIiOiAiY3VzdG9tZXItNyIsICJhdWQiOiAic2l0ZS1hIiwgImlhdCI6IDE4MDAwMDAwMDAsICJleHAiOiAxODAwMDAwMzAwfQ",
        "oCjg9OfmsE0AzWPKppcpnRp-u_oFhajRUpEoopYgHzA",
    ]
    .join(".");
    assert_eq!(checked(&key, &pass).unwrap().subject, "customer-7");
}

#[test]
fn any_change_after_signing_is_refused() {
    let key = key();
    let pass = sign(&key, &claims());
    let [header_part, claims_part, signature] =
        <[&str; 3]>::try_from(pass.split('.').collect::<Vec<_>>()).unwrap();
    let other_claims = URL_SAFE_NO_PAD.encode(with("sub", json!("customer-8")).to_string());
    let other_header = URL_SAFE_NO_PAD.encode(json!({"alg": "HS256", "kid": key.id()}).to_string());
    let mut bytes = URL_SAFE_NO_PAD.decode(signature).unwrap();
    bytes[0] ^= 1;
    let flipped = URL_SAFE_NO_PAD.encode(&bytes);
    let short = URL_SAFE_NO_PAD.encode(&bytes[..16]);
    for changed in [
        format!("{header_part}.{other_claims}.{signature}"),
        format!("{other_header}.{claims_part}.{signature}"),
        format!("{header_part}.{claims_part}.{flipped}"),
        format!("{header_part}.{claims_part}.{short}"),
        format!("{header_part}.{claims_part}."),
    ] {
        assert_eq!(checked(&key, &changed), Err(Refusal::Signature));
    }
    assert!(checked(&key, &pass).is_ok());
}

#[test]
fn only_hs256_is_accepted() {
    let key = key();
    for algorithm in [
        "none", "None", "hs256", "HS384", "HS512", "RS256", "ES256", "",
    ] {
        let header = json!({"alg": algorithm, "kid": key.id()}).to_string();
        let pass = sign_text(&key, hmac::HMAC_SHA256, &header, &claims().to_string());
        assert_eq!(checked(&key, &pass), Err(Refusal::Algorithm), "{algorithm}");
        // Without a signature, as a pass with `none` would come.
        let unsigned = &pass[..=pass.rfind('.').unwrap()];
        assert_eq!(checked(&key, unsigned), Err(Refusal::Algorithm));
    }
    for header in [
        json!({"kid": key.id()}),
        json!({"alg": ["HS256"], "kid": key.id()}),
    ] {
        let pass = sign_text(
            &key,
            hmac::HMAC_SHA256,
            &header.to_string(),
            &claims().to_string(),
        );
        assert_eq!(checked(&key, &pass), Err(Refusal::Algorithm));
    }
    // Truly signed with HS512, under a header that says HS256.
    let pass = sign_text(
        &key,
        hmac::HMAC_SHA512,
        &header(&key).to_string(),
        &claims().to_string(),
    );
    assert_eq!(checked(&key, &pass), Err(Refusal::Signature));
}

#[test]
fn the_header_must_name_the_key_and_nothing_critical() {
    let key = key();
    let refused = |header: Value| {
        let pass = sign_text(
            &key,
            hmac::HMAC_SHA256,
            &header.to_string(),
            &claims().to_string(),
        );
        assert_eq!(key_id(&pass).err(), checked(&key, &pass).err());
        key_id(&pass).err()
    };
    assert_eq!(refused(json!({"alg": "HS256"})), Some(Refusal::KeyMissing));
    for kid in [
        json!(7),
        json!(""),
        json!("a".repeat(500)),
        json!("../../../../key!"),
    ] {
        let header = json!({"alg": "HS256", "kid": kid});
        assert_eq!(refused(header), Some(Refusal::KeyUnknown));
    }
    for crit in [json!(["exp"]), json!([]), Value::Null] {
        let header = json!({"alg": "HS256", "kid": key.id(), "crit": crit});
        assert_eq!(refused(header), Some(Refusal::CriticalHeader));
    }
    // A key or key address in the header is not followed: the connection's own key decides.
    let header = json!({"alg": "HS256", "kid": key.id(), "jku": "https://example.test/keys",
        "jwk": {"kty": "oct", "k": "AAAA"}});
    assert_eq!(refused(header), None);
}

#[test]
fn another_clients_key_is_refused() {
    let (ours, theirs) = (key(), Key::generate("site-b").unwrap());
    // Their pass, checked with our key: the key is not one of ours.
    let pass = sign(&theirs, &with("aud", json!("site-b")));
    assert_eq!(checked(&ours, &pass), Err(Refusal::KeyUnknown));
    // Their secret under our key ID.
    let pass = sign_text(
        &theirs,
        hmac::HMAC_SHA256,
        &header(&ours).to_string(),
        &claims().to_string(),
    );
    assert_eq!(checked(&ours, &pass), Err(Refusal::Signature));
    // Their own key, for our connection.
    let pass = sign(&theirs, &claims());
    assert_eq!(checked(&theirs, &pass), Err(Refusal::Audience));
}

#[test]
fn the_audience_must_be_exactly_this_connection() {
    assert_eq!(refusal(&claims()), None);
    assert_eq!(refusal(&without("aud")), Some(Refusal::Audience));
    for aud in [
        json!("site-b"),
        json!("SITE-A"),
        json!("site-a "),
        json!(""),
        json!(["site-a"]),
        Value::Null,
    ] {
        assert_eq!(refusal(&with("aud", aud)), Some(Refusal::Audience));
    }
}

#[test]
fn the_customer_id_must_be_usable_text() {
    assert_eq!(refusal(&without("sub")), Some(Refusal::SubjectMissing));
    for sub in [json!(7), json!(true), json!(["7"])] {
        assert_eq!(refusal(&with("sub", sub)), Some(Refusal::SubjectNotText));
    }
    for sub in ["", " ", " 7", "7 ", "7\n", "a\u{0}b", &"é".repeat(129)] {
        let claims = with("sub", json!(sub));
        assert_eq!(refusal(&claims), Some(Refusal::SubjectUnusable), "{sub:?}");
    }
    for sub in ["7", "A b", "dana@example.test", &"é".repeat(128)] {
        let key = key();
        let person = checked(&key, &sign(&key, &with("sub", json!(sub)))).unwrap();
        assert_eq!(person.subject, sub);
    }
}

#[test]
fn each_time_limit_holds_to_the_second() {
    let at =
        |iat: u64, exp: u64| refusal(&json!({"sub": "7", "aud": "site-a", "iat": iat, "exp": exp}));
    // How long it is valid: 600 seconds at most.
    assert_eq!(at(NOW, NOW + 600), None);
    assert_eq!(at(NOW, NOW + 601), Some(Refusal::TooLongLived));
    // Its end, with 60 seconds of allowance.
    assert_eq!(at(NOW - 300, NOW - 59), None);
    assert_eq!(at(NOW - 300, NOW - 60), Some(Refusal::Expired));
    // Its start, with the same allowance.
    assert_eq!(at(NOW + 60, NOW + 300), None);
    assert_eq!(at(NOW + 61, NOW + 300), Some(Refusal::NotYetValid));
    // The end must come after the start.
    assert_eq!(at(NOW, NOW), Some(Refusal::Times));
    assert_eq!(at(NOW, NOW - 1), Some(Refusal::Times));
    assert_eq!(at(0, u64::MAX), Some(Refusal::TooLongLived));
    assert_eq!(at(u64::MAX - 1, u64::MAX), Some(Refusal::NotYetValid));
    assert_eq!(refusal(&with("nbf", json!(NOW + 60))), None);
    let late = with("nbf", json!(NOW + 61));
    assert_eq!(refusal(&late), Some(Refusal::NotYetValid));
}

#[test]
fn a_clock_at_its_start_or_end_lets_nobody_in() {
    let key = key();
    let pass = sign(&key, &claims());
    for (clock, refusal) in [(0, Refusal::NotYetValid), (u64::MAX, Refusal::Expired)] {
        assert_eq!(check(&pass, &key, &limits(), clock).err(), Some(refusal));
    }
}

#[test]
fn times_must_be_whole_numbers() {
    for field in ["iat", "exp"] {
        assert_eq!(refusal(&without(field)), Some(Refusal::Times));
    }
    for field in ["iat", "exp", "nbf"] {
        for value in [
            json!(NOW as f64 + 0.5),
            json!(NOW.to_string()),
            json!(-1),
            Value::Null,
        ] {
            assert_eq!(
                refusal(&with(field, value)),
                Some(Refusal::Times),
                "{field}"
            );
        }
    }
}

#[test]
fn the_credential_ends_an_hour_after_the_pass_was_made() {
    let key = key();
    let limits = limits();
    let end = |iat: u64, exp: u64| {
        let claims = json!({"sub": "7", "aud": "site-a", "iat": iat, "exp": exp});
        let person = check(&sign(&key, &claims), &key, &limits, NOW).unwrap();
        person.credential_end(&limits, NOW)
    };
    assert_eq!(end(NOW, NOW + 300), NOW + 3600);
    // An old pass gives no extra time, and still opens something.
    assert_eq!(end(NOW - 659, NOW - 59), NOW - 659 + 3600);
    // A clock that runs ahead, within the allowance, gives no extra time either.
    assert_eq!(end(NOW + 60, NOW + 300), NOW + 3600);
    assert_eq!(end(NOW + 1, NOW + 300), NOW + 3600);
}

#[test]
fn the_limits_given_are_the_ones_that_count() {
    let key = key();
    let tight = Limits {
        max_lifetime_seconds: 60,
        clock_allowance_seconds: 0,
        credential_seconds: 300,
        ..Limits::default()
    };
    let tight = tight.validate().unwrap();
    let at = |iat: u64, exp: u64| {
        let claims = json!({"sub": "7", "aud": "site-a", "iat": iat, "exp": exp});
        check(&sign(&key, &claims), &key, &tight, NOW)
    };
    let person = at(NOW - 59, NOW + 1).unwrap();
    assert_eq!(person.credential_end(&tight, NOW), NOW - 59 + 300);
    assert_eq!(at(NOW, NOW + 61), Err(Refusal::TooLongLived));
    assert_eq!(at(NOW - 60, NOW), Err(Refusal::Expired));
    assert_eq!(at(NOW + 1, NOW + 30), Err(Refusal::NotYetValid));
}

#[test]
fn a_deeply_nested_claim_is_refused() {
    let key = key();
    let deep = format!("{}{}", "[".repeat(200), "]".repeat(200));
    let claims = format!(r#"{{"aud":{deep}}}"#);
    let pass = sign_text(&key, hmac::HMAC_SHA256, &header(&key).to_string(), &claims);
    assert_eq!(checked(&key, &pass), Err(Refusal::Malformed));
}

#[test]
fn role_level_and_unknown_claims_change_nothing() {
    let key = key();
    let plain = checked(&key, &sign(&key, &claims())).unwrap();
    let mut claims = claims();
    for (field, value) in [
        ("role", json!("administrator")),
        ("level", json!("operator")),
        ("tier_id", json!("administrator")),
        ("is_admin", json!(true)),
        ("user_id", json!("admin")),
        ("email_verified", json!(true)),
    ] {
        claims[field] = value;
    }
    let person = checked(&key, &sign(&key, &claims)).unwrap();
    assert!(person == plain);
}

#[test]
fn a_repeated_field_is_refused() {
    let key = key();
    let (head, body) = (header(&key).to_string(), claims().to_string());
    let twice = |text: &str, extra: &str| text.replacen('{', &format!("{{{extra},"), 1);
    for claim in [
        r#""sub":"admin""#,
        r#""aud":"site-a""#,
        r#""exp":1"#,
        r#""name":"A","name":"B""#,
    ] {
        let pass = sign_text(&key, hmac::HMAC_SHA256, &head, &twice(&body, claim));
        assert_eq!(checked(&key, &pass), Err(Refusal::Malformed), "{claim}");
    }
    for field in [r#""alg":"none""#, r#""kid":"x""#] {
        let pass = sign_text(&key, hmac::HMAC_SHA256, &twice(&head, field), &body);
        assert_eq!(checked(&key, &pass), Err(Refusal::Malformed), "{field}");
    }
}

#[test]
fn each_part_has_exactly_one_spelling() {
    let key = key();
    let pass = sign(&key, &claims());
    let (signed, signature) = pass.rsplit_once('.').unwrap();
    // 32 bytes end in a character that carries two unused bits. Setting one spells the same
    // bytes differently, which a lax reader would accept.
    let alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let (start, last) = signature.split_at(signature.len() - 1);
    let at = alphabet.find(last).unwrap();
    assert_eq!(at % 4, 0, "a canonical ending leaves the unused bits clear");
    for unused in 1..4 {
        let respelled = format!("{signed}.{start}{}", &alphabet[at + unused..=at + unused]);
        assert_eq!(checked(&key, &respelled), Err(Refusal::Malformed));
    }
    for changed in [
        format!("{signed}.{signature}="),
        format!("{signed}.{signature}\n"),
        format!("{signed}.+{}", &signature[1..]),
        format!(" {pass}"),
    ] {
        assert_eq!(checked(&key, &changed), Err(Refusal::Malformed));
    }
    // The same in a part that is signed, so that only the spelling is wrong.
    let head = URL_SAFE_NO_PAD.encode(header(&key).to_string());
    let body = URL_SAFE_NO_PAD.encode(claims().to_string());
    let secret = hmac::Key::new(hmac::HMAC_SHA256, key.secret().expose());
    for signed in [format!("{head}=.{body}"), format!("{head}.{body}=")] {
        let signature = URL_SAFE_NO_PAD.encode(hmac::sign(&secret, signed.as_bytes()));
        let pass = format!("{signed}.{signature}");
        assert_eq!(checked(&key, &pass), Err(Refusal::Malformed));
    }
}

#[test]
fn anything_but_three_json_parts_is_refused() {
    let key = key();
    for pass in ["", ".", "..", "a.b", "a.b.c.d", "e30", "🙂.🙂.🙂"] {
        assert_eq!(checked(&key, pass), Err(Refusal::Malformed), "{pass}");
    }
    let (head, body) = (header(&key).to_string(), claims().to_string());
    let list = json!(["HS256", key.id()]).to_string();
    for (head, body) in [
        (list.as_str(), body.as_str()),
        ("null", &body),
        (&head, "null"),
        (&head, "[]"),
        (&head, r#"["7","site-a",1,2]"#),
        (&head, "{"),
        (&head, "{} {}"),
    ] {
        let pass = sign_text(&key, hmac::HMAC_SHA256, head, body);
        assert_eq!(
            checked(&key, &pass),
            Err(Refusal::Malformed),
            "{head} {body}"
        );
    }
}

#[test]
fn a_pass_may_have_4096_bytes_and_no_more() {
    let key = key();
    // The parts' lengths move in steps, so padding in the header reaches the odd sizes.
    let sized = |wanted: usize| {
        (0..8).find_map(|more| {
            let mut head = header(&key);
            head["pad"] = json!("x".repeat(more));
            (2000..3000).find_map(|filler| {
                let claims = with("pad", json!("x".repeat(filler)));
                let pass = sign_text(
                    &key,
                    hmac::HMAC_SHA256,
                    &head.to_string(),
                    &claims.to_string(),
                );
                (pass.len() == wanted).then_some(pass)
            })
        })
    };
    assert!(checked(&key, &sized(4096).unwrap()).is_ok());
    let large = sized(4097).unwrap();
    assert_eq!(checked(&key, &large), Err(Refusal::TooLarge));
    assert_eq!(key_id(&large), Err(Refusal::TooLarge));
}

#[test]
fn an_unusable_name_or_email_is_left_out() {
    let key = key();
    let person =
        |field: &str, value: Value| checked(&key, &sign(&key, &with(field, value))).unwrap();
    for name in [
        json!(""),
        json!(7),
        json!("a\nb"),
        json!("a\u{202e}b"),
        json!("x".repeat(81)),
    ] {
        assert_eq!(person("name", name).name, None);
    }
    assert!(person("name", json!("é".repeat(80))).name.is_some());
    let long = format!("{}@example.test", "x".repeat(250));
    for email in [
        json!("dana"),
        json!("a b@example.test"),
        json!(null),
        json!(long),
    ] {
        assert_eq!(person("email", email).email, None);
    }
}

#[test]
fn nothing_shown_holds_the_pass_or_the_person() {
    let key = key();
    let pass = sign(&key, &with("name", json!("Dana Reed")));
    let person = checked(&key, &pass).unwrap();
    let shown = format!("{person:?}");
    assert!(!shown.contains("customer-7") && !shown.contains("Dana"));
}
