#![allow(clippy::unwrap_used)]
use super::*;
use std::sync::Mutex;

/// The Base64 of the 24 bytes 0 to 23.
const TEXT: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYX";

fn token() -> String {
    format!("whsec_{TEXT}")
}

fn read(change: impl FnOnce(&mut Value)) -> Result<Target, String> {
    let mut from = json!({"url":"https://a.example/hook?x=1","token":token()});
    change(&mut from);
    Target::read(&from, "at").map_err(|fault| {
        let error = fault.body(&Value::Null)["error"].clone();
        let field = &error["data"][0]["fieldViolations"][0]["field"];
        assert_eq!(error["code"], -32602);
        field.as_str().unwrap().to_owned()
    })
}

#[test]
fn only_a_plain_https_address_with_a_host_name_is_taken() {
    assert_eq!(read(|_| ()).unwrap().host(), "a.example");
    let named = read(|from| from["url"] = json!("https://a.example:443/"));
    assert!(named.is_ok(), "the ordinary port may be named");
    let long = format!("https://a.example/{}", "x".repeat(URL_CHARS));
    for url in [
        "",
        "hook",
        "http://a.example/",
        "https://a.example:8443/",
        "https://127.0.0.1/",
        "https://2130706433/",
        "https://[::1]/",
        concat!("https://", "user", "@a.example/"),
        concat!("https://", "user:", "word", "@a.example/"),
        "https://a.example/#part",
        long.as_str(),
    ] {
        let refused = read(|from| from["url"] = json!(url));
        assert_eq!(refused.err().as_deref(), Some("at.url"), "{url}");
    }
}

#[test]
fn a_signing_key_of_the_right_form_is_required() {
    for size in [24, 64] {
        let token = format!("whsec_{}", BASE64.encode(vec![1; size]));
        assert_eq!(
            read(|from| from["token"] = json!(token)).unwrap().key.len(),
            size
        );
    }
    let short = format!("whsec_{}", BASE64.encode([1; 23]));
    let long = format!("whsec_{}", BASE64.encode([1; 65]));
    for token in ["", TEXT, "whsec_", "whsec_???", &short, &long] {
        let refused = read(|from| from["token"] = json!(token));
        assert_eq!(refused.err().as_deref(), Some("at.token"));
    }
}

#[test]
fn credentials_that_would_add_a_header_are_refused() {
    let with = |given: Value| read(|from| from["authentication"] = given);
    assert!(with(json!({"scheme":"Bearer","credentials":"abc"})).is_ok());
    assert!(with(json!({"scheme":"Bearer"})).is_ok());
    for (given, field) in [
        (json!("Bearer"), "at.authentication"),
        (json!({"credentials":"abc"}), "at.authentication.scheme"),
        (json!({"scheme":"Bearer x"}), "at.authentication.scheme"),
        (
            json!({"scheme":"Bearer","credentials":"a\r\nx-other: b"}),
            "at.authentication.credentials",
        ),
    ] {
        assert_eq!(with(given).err().as_deref(), Some(field));
    }
}

#[test]
fn a_message_is_signed_as_standard_webhooks_describe() {
    let target = read(|from| {
        from["authentication"] = json!({"scheme":"Bearer","credentials":"abc"});
    })
    .unwrap();
    let headers = target.headers("msg_1", 1_700_000_000, b"{}").unwrap();
    let key: Vec<u8> = (0..24).collect();
    let expected = hmac_sha256(&key, b"msg_1.1700000000.{}");
    let expected = format!("v1,{}", BASE64.encode(expected));
    assert_eq!(headers["webhook-id"], "msg_1");
    assert_eq!(headers["webhook-timestamp"], "1700000000");
    assert_eq!(headers["webhook-signature"], expected.as_str());
    assert_eq!(headers["authorization"], "Bearer abc");
    // Neither the key nor the credentials stand in a log of the headers.
    let printed = format!("{headers:?}");
    assert!(!printed.contains(TEXT) && !printed.contains("abc"));
}

/// An address that answers a code check in one way.
struct Fixed {
    answer: fn(&Value) -> Result<(u16, String), Failure>,
    seen: Mutex<Vec<Value>>,
}

impl Post for Fixed {
    async fn post(
        &self,
        _url: &Url,
        headers: HeaderMap,
        body: Vec<u8>,
        _limit: Duration,
        _most: usize,
    ) -> Result<Answer, Failure> {
        let id = headers["webhook-id"].to_str().unwrap();
        assert!(id.starts_with("msg_verification_"));
        let sent: Value = serde_json::from_slice(&body).unwrap();
        let answer = (self.answer)(&sent);
        self.seen.lock().unwrap().push(sent);
        answer.map(|(status, body)| Answer {
            status,
            body: body.into_bytes(),
        })
    }
}

async fn confirmed(
    answer: fn(&Value) -> Result<(u16, String), Failure>,
) -> Result<(), &'static str> {
    let net = Fixed {
        answer,
        seen: Mutex::default(),
    };
    let target = read(|_| ()).unwrap();
    let result = target.confirm(&net).await.unwrap();
    let seen = net.seen.lock().unwrap();
    assert_eq!(seen[0]["type"], "verification");
    assert_eq!(seen[0]["challenge"].as_str().unwrap().len(), 43);
    result
}

fn code(sent: &Value) -> String {
    json!({"challenge":sent["challenge"]}).to_string()
}

#[tokio::test]
async fn only_the_code_alone_in_a_good_answer_confirms_an_address() {
    assert_eq!(confirmed(|sent| Ok((200, code(sent)))).await, Ok(()));
    assert_eq!(confirmed(|sent| Ok((204, code(sent)))).await, Ok(()));
    let failed = Err("challenge_failed");
    assert_eq!(confirmed(|sent| Ok((200, sent.to_string()))).await, failed);
    assert_eq!(confirmed(|_| Ok((200, String::new()))).await, failed);
    let wrong = |_: &Value| Ok((200, json!({"challenge":"another"}).to_string()));
    assert_eq!(confirmed(wrong).await, failed);
    let bare = |sent: &Value| Ok((200, sent["challenge"].to_string()));
    assert_eq!(confirmed(bare).await, failed);
    // The code in an answer that is no success counts for nothing.
    assert_eq!(
        confirmed(|sent| Ok((302, code(sent)))).await,
        Err("http_3xx")
    );
    assert_eq!(
        confirmed(|sent| Ok((404, code(sent)))).await,
        Err("http_4xx")
    );
    assert_eq!(
        confirmed(|sent| Ok((500, code(sent)))).await,
        Err("http_5xx")
    );
    assert_eq!(
        confirmed(|_| Err(Failure::Address)).await,
        Err("address_refused")
    );
    assert_eq!(confirmed(|_| Err(Failure::Timeout)).await, Err("timeout"));
}

#[tokio::test]
async fn an_inner_address_gets_no_code_check() {
    let target = read(|from| from["url"] = json!("https://localhost/")).unwrap();
    let result = target.confirm(&Network).await.unwrap();
    assert_eq!(result, Err("address_refused"));
}

#[test]
fn what_a_caller_sees_leaves_out_the_key_and_the_credentials() {
    let target = read(|from| {
        from["authentication"] = json!({"scheme":"Bearer","credentials":"abc"});
    })
    .unwrap();
    let expected = json!({"taskId":"t","id":"c","url":"https://a.example/hook?x=1",
        "authentication":{"scheme":"Bearer"}});
    assert_eq!(shown("t", "c", &target), expected);
}
