use super::*;
use serde_json::json;
use webagent_outside_agents::EndReason;

const ORIGIN: &str = "https://app.example";

fn headers(name: header::HeaderName, value: &str) -> HeaderMap {
    HeaderMap::from_iter([(name, HeaderValue::from_str(value).unwrap())])
}

#[test]
fn only_a_bearer_token_is_read_from_the_header() {
    let sent = |value: &str| bearer(&headers(header::AUTHORIZATION, value)).map(str::to_owned);
    assert_eq!(sent("Bearer abc").as_deref(), Some("abc"));
    assert_eq!(sent("bearer  abc").as_deref(), Some("abc"));
    for other in ["Basic abc", "Bearer", "abc", ""] {
        assert_eq!(sent(other), None, "{other}");
    }
    assert_eq!(bearer(&HeaderMap::new()), None);
}

#[test]
fn a_request_from_a_page_without_https_is_refused() {
    assert!(origin_allowed(&HeaderMap::new()));
    assert!(origin_allowed(&headers(
        header::ORIGIN,
        "https://claude.ai"
    )));
    for origin in ["null", "http://claude.ai", "http://localhost:3000", ""] {
        assert!(
            !origin_allowed(&headers(header::ORIGIN, origin)),
            "{origin}"
        );
    }
}

#[test]
fn a_refused_token_names_the_sign_in_document_of_its_address() {
    assert_eq!(
        challenge(ORIGIN, "agent/helper/mcp", false),
        "Bearer resource_metadata=\"https://app.example/.well-known/oauth-protected-resource\
         /agent/helper/mcp\", scope=\"agent\""
    );
    assert!(challenge(ORIGIN, "agent/helper/a2a", true)
        .ends_with("/agent/helper/a2a\", scope=\"agent\", error=\"invalid_token\""));
}

#[test]
fn every_refusal_has_its_status_and_only_a_sign_in_asks_for_one() {
    let from = |standing| closed(standing, || "challenge".into()).unwrap_err();
    let cases = [
        (from(None), 401, true),
        (from(Some(Standing::Ended(EndReason::Person))), 401, true),
        (from(Some(Standing::Paused(Pause::LevelOff))), 403, false),
        (from(Some(Standing::Paused(Pause::NoAccess))), 403, false),
        (from(Some(Standing::Paused(Pause::AppOff))), 404, false),
        (Refusal::Origin, 403, false),
        (Refusal::TooMany(7), 429, false),
        (Refusal::from(anyhow::anyhow!("secret detail")), 500, false),
    ];
    for (refusal, status, sign_in) in cases {
        assert!(!refusal.text().contains("secret detail"));
        let answer = refusal.answer(json!({}));
        assert_eq!(answer.status().as_u16(), status);
        let headers = answer.headers();
        assert_eq!(headers.contains_key(header::WWW_AUTHENTICATE), sign_in);
        assert_eq!(headers.contains_key(header::RETRY_AFTER), status == 429);
    }
}
