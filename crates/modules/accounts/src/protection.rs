pub fn valid_origin(origin: Option<&str>, host: &str, secure: bool) -> bool {
    origin.is_none_or(|v| {
        v == format!("https://{host}") || (!secure && v == format!("http://{host}"))
    })
}
pub fn valid_csrf(method: &str, expected: &str, supplied: Option<&str>) -> bool {
    matches!(method, "GET" | "HEAD" | "OPTIONS")
        || same_secret(supplied.unwrap_or("").as_bytes(), expected.as_bytes())
}
/// Compares a supplied secret with the expected one in time that depends only on the length,
/// so response timing does not reveal how many leading bytes of a guess were right.
fn same_secret(supplied: &[u8], expected: &[u8]) -> bool {
    supplied.len() == expected.len()
        && std::hint::black_box(
            supplied
                .iter()
                .zip(expected)
                .fold(0u8, |diff, (a, b)| diff | (a ^ b)),
        ) == 0
}
pub fn session_cookie(token: &str, duration: u64, secure: bool) -> String {
    format!(
        "v3_session={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={duration}{}",
        if secure { "; Secure" } else { "" }
    )
}
/// Parse the established cookie name without exposing session storage details to hosts.
pub fn session_token(headers: &axum::http::HeaderMap) -> &str {
    headers
        .get("cookie")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .find_map(|v| v.trim().strip_prefix("v3_session="))
        .unwrap_or("")
}
/// Seconds the browser id cookie lasts: 400 days, the longest lifetime browsers keep.
const BROWSER_COOKIE_SECONDS: u64 = 400 * 86_400;
/// Whether `id` has the browser id's shape: a random UUID in its hyphenated form.
pub fn valid_browser_id(id: &str) -> bool {
    id.len() == 36 && uuid::Uuid::try_parse(id).is_ok()
}
/// The browser id from the first-party `v3_browser` cookie, when it is well formed. The app sets
/// it to a random id on a browser's first guest so the per-browser daily guest cap can count
/// that browser; it says nothing about the device.
pub fn browser_id(headers: &axum::http::HeaderMap) -> Option<&str> {
    headers
        .get("cookie")
        .and_then(|v| v.to_str().ok())?
        .split(';')
        .find_map(|v| v.trim().strip_prefix("v3_browser="))
        .filter(|id| valid_browser_id(id))
}
/// The `v3_browser` cookie that keeps `id` in this browser.
pub fn browser_cookie(id: &str, secure: bool) -> String {
    format!(
        "v3_browser={id}; HttpOnly; SameSite=Lax; Path=/; Max-Age={BROWSER_COOKIE_SECONDS}{}",
        if secure { "; Secure" } else { "" }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn origin_csrf_and_secure_cookie_contract() {
        assert!(valid_origin(None, "app.test", true));
        assert!(valid_origin(Some("https://app.test"), "app.test", true));
        assert!(!valid_origin(Some("http://app.test"), "app.test", true));
        assert!(!valid_origin(Some("https://other.test"), "app.test", true));
        assert!(valid_csrf("GET", "csrf", None));
        assert!(!valid_csrf("POST", "csrf", None));
        assert!(valid_csrf("POST", "csrf", Some("csrf")));
        assert!(!valid_csrf("POST", "csrf", Some("csrg")));
        assert!(!valid_csrf("POST", "csrf", Some("csrf2")));
        assert!(!valid_csrf("POST", "csrf", Some("")));
        assert!(session_cookie("token", 600, true).ends_with("; Secure"));
        assert!(session_cookie("token", 600, false).contains("HttpOnly; SameSite=Strict"));
    }
    #[test]
    fn browser_id_reads_only_a_well_formed_cookie() {
        let id = "0b6f7c1e-4d2a-4c8e-9f3b-2a1d5e6c7b80";
        let mut headers = axum::http::HeaderMap::new();
        headers.insert(
            "cookie",
            format!("v3_session=x; v3_browser={id}").parse().unwrap(),
        );
        assert_eq!(browser_id(&headers), Some(id));
        headers.insert("cookie", "v3_browser=not-an-id".parse().unwrap());
        assert_eq!(browser_id(&headers), None);
        assert!(browser_cookie(id, true).ends_with("; Secure"));
        assert!(browser_cookie(id, false).starts_with(&format!("v3_browser={id}; HttpOnly")));
    }
    #[test]
    fn session_cookie_parser_keeps_first_exact_name_and_rejects_invalid_header_text() {
        use axum::http::{HeaderMap, HeaderValue};
        let mut headers = HeaderMap::new();
        assert_eq!(session_token(&headers), "");
        headers.insert(
            "cookie",
            HeaderValue::from_static(
                "other=value; v3_session_suffix=wrong; v3_session=first; v3_session=second",
            ),
        );
        assert_eq!(session_token(&headers), "first");
        headers.insert("cookie", HeaderValue::from_bytes(&[0xff]).unwrap());
        assert_eq!(session_token(&headers), "");
    }
}
