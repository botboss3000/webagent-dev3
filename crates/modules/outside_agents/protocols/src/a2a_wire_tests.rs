#![allow(clippy::unwrap_used)]
use super::*;

fn message(parts: Value) -> Value {
    json!({"message":{"messageId":"m","role":"ROLE_USER","parts":parts}})
}

/// The code and the named field or reason of the refusal.
fn refused(params: &Value) -> (i64, String) {
    let Err(fault) = Sent::read(params) else {
        panic!("accepted: {params}");
    };
    let error = fault.body(&json!(1))["error"].clone();
    let data = &error["data"][0];
    let name = data["fieldViolations"][0]["field"]
        .as_str()
        .or(data["reason"].as_str());
    (
        error["code"].as_i64().unwrap(),
        name.unwrap_or_default().to_owned(),
    )
}

#[test]
fn text_and_data_become_one_message_and_files_keep_their_bytes() {
    // "-_8" is the address-safe form of "+/8=".
    let sent = Sent::read(&message(json!([
        {"text":"Hello","filename":""},
        {"data":{"a":1}},
        {"raw":"-_8","mediaType":"Text/Plain; charset=utf-8","filename":"a.txt"},
        {"raw":"+/8=","mediaType":"text/plain"}])))
    .unwrap();
    assert_eq!(sent.text, "Hello\n\nData from the caller:\n{\"a\":1}");
    let files: Vec<_> = sent
        .files
        .iter()
        .map(|file| (&*file.name, &*file.media_type, &*file.data))
        .collect();
    assert_eq!(
        files,
        [
            ("a.txt", "text/plain", "+/8="),
            ("file-4", "text/plain", "+/8=")
        ]
    );
    assert!(!sent.immediately && !sent.history);
    assert_eq!((sent.context, sent.task), (None, None));
}

#[test]
fn a_message_that_cannot_be_taken_names_the_field() {
    let hello = json!([{"text":"Hello"}]);
    let with = |name: &str, value: Value| {
        let mut params = message(hello.clone());
        params["message"][name] = value;
        params
    };
    for (params, field) in [
        (json!({}), "message"),
        (with("role", json!("ROLE_AGENT")), "message.role"),
        (with("messageId", json!("")), "message.messageId"),
        (
            with("messageId", json!("x".repeat(129))),
            "message.messageId",
        ),
        (with("contextId", json!(7)), "message.contextId"),
        (with("parts", json!([])), "message.parts"),
        (with("parts", json!([{"text":"  "}])), "message.parts"),
        (with("parts", json!([{}])), "message.parts[0]"),
        (
            with("parts", json!([{"text":"a","data":1}])),
            "message.parts[0]",
        ),
        (
            with("parts", json!([{"raw":"!!","mediaType":"text/plain"}])),
            "message.parts[0]",
        ),
        (
            with(
                "parts",
                json!([{"raw":"YQ==","mediaType":"text/plain","filename":"../a"}]),
            ),
            "message.parts[0]",
        ),
    ] {
        assert_eq!(refused(&params), (INVALID_PARAMS, field.to_owned()));
    }
    let many = vec![json!({"raw":"YQ==","mediaType":"text/plain"}); FILES + 1];
    assert_eq!(refused(&message(json!(many))).0, INVALID_PARAMS);
}

#[test]
fn an_address_an_unusable_type_and_a_call_back_are_refused() {
    let content = (-32005, "CONTENT_TYPE_NOT_SUPPORTED".to_owned());
    for part in [
        json!({"url":"https://files.example/a","mediaType":"text/plain"}),
        json!({"raw":"YQ==","mediaType":"application/x-msdownload"}),
        json!({"raw":"YQ=="}),
    ] {
        assert_eq!(refused(&message(json!([part]))), content);
    }
    let mut params = message(json!([{"text":"Hello"}]));
    for (modes, taken) in [
        (json!(["image/png"]), false),
        (json!(["image/png", "text/*"]), true),
        (json!(["Text/Plain"]), true),
        (json!([]), true),
    ] {
        params["configuration"] = json!({"acceptedOutputModes":modes});
        if taken {
            assert!(Sent::read(&params).is_ok());
        } else {
            assert_eq!(refused(&params), content);
        }
    }
    params["configuration"] = json!({"taskPushNotificationConfig":{"url":"https://a.example"}});
    let none = (-32003, "PUSH_NOTIFICATION_NOT_SUPPORTED".to_owned());
    assert_eq!(refused(&params), none);
}

#[test]
fn the_apps_own_faults_tell_nothing_and_its_refusals_keep_their_words() {
    let body = |error: ApiError| Fault::from(error).body(&json!(7));
    let fault = body(ApiError(
        StatusCode::INTERNAL_SERVER_ERROR,
        "secret detail".into(),
    ));
    assert!(!fault.to_string().contains("secret detail"));
    assert_eq!(
        (&fault["id"], &fault["jsonrpc"]),
        (&json!(7), &json!("2.0"))
    );
    let refusal = body(ApiError(
        StatusCode::FORBIDDEN,
        "Daily limit reached".into(),
    ));
    assert_eq!(refusal["error"]["message"], "Daily limit reached");
    assert_eq!(refusal["error"]["data"][0]["reason"], "REFUSED");
}

#[test]
fn too_many_calls_say_when_to_come_back() {
    let answer = Fault::from(Refusal::TooMany(9));
    let info = answer.body(&json!(1))["error"]["data"][0].clone();
    assert_eq!(info["reason"], "RATE_LIMITED");
    assert_eq!(info["metadata"]["retryAfterSeconds"], "9");
    let answer = answer.answer(&json!(1));
    assert_eq!(answer.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(answer.headers()["retry-after"], "9");
}
