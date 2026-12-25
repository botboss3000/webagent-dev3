#![allow(clippy::unwrap_used)]
use super::*;
use crate::store::State as At;

fn parts(uri: &str, headers: &[(&'static str, &str)]) -> Parts {
    let mut request = axum::http::Request::builder().uri(uri);
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    request.body(()).unwrap().into_parts().0
}

fn code(fault: &Fault) -> (i64, String) {
    let error = fault.body(&Value::Null)["error"].clone();
    let reason = error["data"][0]["reason"].as_str().unwrap_or_default();
    (error["code"].as_i64().unwrap(), reason.to_owned())
}

#[test]
fn only_version_one_is_served() {
    for (uri, headers, served) in [
        ("/a", vec![("A2A-Version", "1.0")], true),
        ("/a?A2A-Version=1.0", vec![], true),
        ("/a", vec![], false),
        ("/a", vec![("A2A-Version", "0.3")], false),
        ("/a?A2A-Version=1.0", vec![("A2A-Version", "0.3")], false),
    ] {
        assert_eq!(version_ok(&parts(uri, &headers)), served, "{uri}");
    }
}

#[tokio::test]
async fn a_body_that_is_no_single_request_is_refused() {
    let json = [("Content-Type", "application/json; charset=utf-8")];
    let good = r#"{"jsonrpc":"2.0","id":1,"method":"GetTask","params":{"id":"t"}}"#;
    let read = Call::read(&parts("/a", &json), Body::from(good)).await;
    let call = read.unwrap();
    assert_eq!((call.id, call.method.as_str()), (json!(1), "GetTask"));
    for (body, expected) in [
        ("{", PARSE_ERROR),
        ("[]", INVALID_REQUEST),
        (r#"{"id":1,"method":"GetTask"}"#, INVALID_REQUEST),
        (r#"{"jsonrpc":"2.0","method":"GetTask"}"#, INVALID_REQUEST),
        (
            r#"{"jsonrpc":"2.0","id":{},"method":"GetTask"}"#,
            INVALID_REQUEST,
        ),
    ] {
        let read = Call::read(&parts("/a", &json), Body::from(body)).await;
        let (status, fault) = read.unwrap_err();
        assert_eq!((status.as_u16(), code(&fault).0), (400, expected), "{body}");
    }
    let read = Call::read(&parts("/a", &[]), Body::from(good)).await;
    assert_eq!(read.unwrap_err().0.as_u16(), 415);
    let large = Body::from(vec![b' '; MAX_BODY + 1]);
    let read = Call::read(&parts("/a", &json), large).await;
    assert_eq!(read.unwrap_err().0.as_u16(), 413);
}

#[test]
fn a_task_takes_no_further_message() {
    let mut ask = crate::a2a_task::tests::ask(At::Working);
    assert_eq!(code(&no_more(None, None)).0, -32001);
    assert_eq!(code(&no_more(Some(&ask), Some("other"))).0, -32602);
    let busy = (-32004, "TASK_BUSY".to_owned());
    assert_eq!(code(&no_more(Some(&ask), Some("chat"))), busy);
    ask.state = At::Waiting;
    assert_eq!(code(&no_more(Some(&ask), None)), busy);
    ask.state = At::Completed;
    let ended = (-32004, "UNSUPPORTED_OPERATION".to_owned());
    assert_eq!(code(&no_more(Some(&ask), None)), ended);
}
