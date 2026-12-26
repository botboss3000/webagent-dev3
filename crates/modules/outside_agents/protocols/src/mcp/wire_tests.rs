use super::*;
use axum::http::HeaderName;

const META: &str = "io.modelcontextprotocol";

fn headers(sent: &[(&'static str, &str)]) -> HeaderMap {
    sent.iter()
        .map(|(name, value)| (HeaderName::from_static(name), value.parse().unwrap()))
        .collect()
}

/// A complete call of the current form.
fn current(method: &str, name: Option<&str>) -> Value {
    let mut params = json!({"_meta":{
        format!("{META}/protocolVersion"):CURRENT,format!("{META}/clientCapabilities"):{}}});
    if let Some(name) = name {
        params["name"] = json!(name);
    }
    json!({"jsonrpc":"2.0","id":7,"method":method,"params":params})
}

fn code(sent: &[(&'static str, &str)], body: &Value) -> i64 {
    match read(&headers(sent), body.to_string().as_bytes()) {
        Err(fault) => {
            assert_eq!(fault.status, StatusCode::BAD_REQUEST);
            fault.code
        }
        Ok(call) => panic!("accepted: {call:?}"),
    }
}

#[test]
fn what_is_no_single_message_is_refused() {
    let read = |body: &str| read(&HeaderMap::new(), body.as_bytes());
    assert_eq!(read("{").unwrap_err().code, PARSE);
    for body in [
        "[]",
        r#"[{"jsonrpc":"2.0","id":1,"method":"ping"}]"#,
        r#""ping""#,
        r#"{"id":1,"method":"ping"}"#,
        r#"{"jsonrpc":"1.0","id":1,"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":1,"result":{}}"#,
        r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":{},"method":"ping"}"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"ping","params":[]}"#,
    ] {
        assert_eq!(read(body).unwrap_err().code, INVALID_REQUEST, "{body}");
    }
    let note = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
    assert!(read(note).unwrap().is_none());
}

#[test]
fn the_version_tells_the_two_generations_apart() {
    let form = |version: Option<&str>, body: &Value| {
        let mut sent = vec![("mcp-method", "tools/list")];
        sent.extend(version.map(|version| ("mcp-protocol-version", version)));
        read(&headers(&sent), body.to_string().as_bytes()).map(|call| call.unwrap().form)
    };
    let list = json!({"jsonrpc":"2.0","id":"a","method":"tools/list"});
    let modern = current("tools/list", None);
    assert_eq!(form(Some(CURRENT), &modern).unwrap(), Form::Current);
    assert_eq!(form(None, &list).unwrap(), Form::Older);
    for version in OLDER {
        assert_eq!(form(Some(version), &list).unwrap(), Form::Older);
    }
    let hello = json!({"jsonrpc":"2.0","id":1,"method":"initialize",
        "params":{"protocolVersion":"2027-01-01"}});
    assert_eq!(form(Some("2027-01-01"), &hello).unwrap(), Form::Older);
    let fault = form(Some("2027-01-01"), &list).unwrap_err();
    assert_eq!(fault.code, VERSION);
    assert_eq!(
        fault.data.unwrap(),
        json!({"supported":[CURRENT],"requested":"2027-01-01"})
    );
}

#[test]
fn the_headers_of_the_current_form_must_say_what_the_body_says() {
    let version = ("mcp-protocol-version", CURRENT);
    let method = ("mcp-method", "tools/call");
    let body = current("tools/call", Some("ask_agent"));
    for name in ["ask_agent", "=?base64?YXNrX2FnZW50?="] {
        let sent = headers(&[version, method, ("mcp-name", name)]);
        assert!(read(&sent, body.to_string().as_bytes()).is_ok(), "{name}");
    }
    let name = ("mcp-name", "ask_agent");
    for sent in [
        vec![method, name],
        vec![("mcp-protocol-version", "2025-11-25"), method, name],
        vec![version, name],
        vec![version, ("mcp-method", "tools/list"), name],
        vec![version, method],
        vec![version, method, ("mcp-name", "check_request")],
        vec![version, method, ("mcp-name", "=?base64?%%?=")],
    ] {
        assert_eq!(code(&sent, &body), HEADER_MISMATCH, "{sent:?}");
    }

    let mut bare = body.clone();
    bare["params"]["_meta"]
        .as_object_mut()
        .unwrap()
        .remove(&format!("{META}/clientCapabilities"));
    assert_eq!(code(&[version, method, name], &bare), INVALID_PARAMS);
    bare["params"]["_meta"] = Value::Null;
    assert_eq!(code(&[version, method, name], &bare), INVALID_PARAMS);

    let mut later = body;
    later["params"]["_meta"][format!("{META}/protocolVersion")] = json!("2027-01-01");
    let sent = [("mcp-protocol-version", "2027-01-01"), method, name];
    assert_eq!(code(&sent, &later), VERSION);
}

#[test]
fn only_what_this_one_request_declares_counts() {
    let declared = |abilities: Value| {
        let mut body = current("tools/list", None);
        body["params"]["_meta"][format!("{META}/clientCapabilities")] = abilities;
        let sent = headers(&[
            ("mcp-protocol-version", CURRENT),
            ("mcp-method", "tools/list"),
        ]);
        let call = read(&sent, body.to_string().as_bytes()).unwrap().unwrap();
        (call.declared.tasks, call.declared.url)
    };
    assert_eq!(declared(json!({})), (false, false));
    // Without a mode it can show forms alone.
    assert_eq!(declared(json!({"elicitation":{}})), (false, false));
    assert_eq!(
        declared(json!({"elicitation":{"form":{}},"extensions":{}})),
        (false, false)
    );
    assert_eq!(declared(json!({"elicitation":{"url":{}}})), (false, true));
    assert_eq!(
        declared(json!({"extensions":{TASKS:{}},"elicitation":{"url":{}}})),
        (true, true)
    );
    let older = json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{"_meta":{
        format!("{META}/clientCapabilities"):{"extensions":{TASKS:{}}}}}});
    let call = read(&HeaderMap::new(), older.to_string().as_bytes());
    assert_eq!(call.unwrap().unwrap().declared, Declared::default());
}

#[test]
fn a_task_method_needs_the_extension_and_the_name_of_its_task() {
    for method in TASK_METHODS {
        let version = ("mcp-protocol-version", CURRENT);
        let method = ("mcp-method", method);
        let mut body = current(method.1, None);
        body["params"]["taskId"] = json!("a-task");
        let name = ("mcp-name", "a-task");
        let sent = headers(&[version, method, name]);
        let fault = read(&sent, body.to_string().as_bytes()).unwrap_err();
        assert_eq!(
            (fault.code, fault.status),
            (CAPABILITY, StatusCode::BAD_REQUEST)
        );
        assert_eq!(
            fault.data.unwrap(),
            json!({"requiredCapabilities":{"extensions":{TASKS:{}}}})
        );
        body["params"]["_meta"][format!("{META}/clientCapabilities")] =
            json!({"extensions":{TASKS:{}}});
        assert!(read(&sent, body.to_string().as_bytes()).is_ok());
        for wrong in [
            vec![version, method],
            vec![version, method, ("mcp-name", "b")],
        ] {
            assert_eq!(code(&wrong, &body), HEADER_MISMATCH);
        }
    }
}
