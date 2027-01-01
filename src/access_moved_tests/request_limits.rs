//! Tests of `webagent_app_access::request_limits` that need the whole app (root split AA1 kept them in the root).
#[allow(unused_imports)]
use crate::access_test_prelude::*;
#[allow(unused_imports)]
use crate::*;
#[allow(unused_imports)]
use webagent_app_access::request_limits::*;
#[cfg(test)]
mod tests {
    use super::{address_lane, counted_by_address, stream_slot, user_lane, STREAMS_PER_USER};
    #[test]
    fn open_streams_are_capped_per_user_and_freed_on_drop() {
        let held: Vec<_> = (0..STREAMS_PER_USER)
            .map(|_| stream_slot("stream-cap-user").unwrap())
            .collect();
        assert!(stream_slot("stream-cap-user").is_none());
        assert!(stream_slot("stream-cap-other").is_some());
        drop(held);
        assert!(stream_slot("stream-cap-user").is_some());
    }
    #[test]
    fn the_sign_in_of_outside_agents_counts_like_the_api() {
        for path in [
            "/api/v3/sessions",
            "/oauth/token",
            "/oauth/register",
            "/.well-known/oauth-authorization-server",
            "/agent/helper/a2a/.well-known/agent-card.json",
        ] {
            assert!(counted_by_address(path), "{path}");
        }
        // Hosted assistants call agents from shared addresses, so `/agent/{name}/mcp` and `/a2a` are counted elsewhere.
        for path in [
            "/app",
            "/web/shell/main.js",
            "/agent/helper/mcp",
            "/agent/helper/a2a",
        ] {
            assert!(!counted_by_address(path), "{path}");
        }
    }
    #[test]
    fn websites_on_the_browser_page_do_not_use_up_the_apps_requests() {
        assert_eq!(
            address_lane("/api/v3/browser/page/hop"),
            ("browser-page", 10)
        );
        assert_eq!(address_lane("/api/v3/browser/sites"), ("api", 1));
    }
    use axum::http::Method;
    #[test]
    fn sends_and_uploads_are_the_limited_lanes() {
        assert_eq!(
            user_lane(&Method::POST, "/sessions/s1/messages"),
            Some("chat_send")
        );
        assert_eq!(user_lane(&Method::POST, "/messages"), Some("chat_send"));
        let people = "/sessions/s1/people-messages";
        assert_eq!(user_lane(&Method::POST, people), Some("people_send"));
        assert_eq!(user_lane(&Method::GET, people), None);
        let help = "/sessions/s1/help";
        assert_eq!(user_lane(&Method::POST, help), Some("help"));
        assert_eq!(user_lane(&Method::DELETE, help), None);
        assert_eq!(
            user_lane(&Method::POST, "/sessions/s1/attachments"),
            Some("upload")
        );
        assert_eq!(
            user_lane(&Method::POST, "/sessions/s1/attachments/a1/describe"),
            Some("upload")
        );
        assert_eq!(user_lane(&Method::GET, "/sessions/s1/messages"), None);
        assert_eq!(
            user_lane(&Method::POST, "/sessions/s1/messages/m1/delivery"),
            None
        );
        assert_eq!(user_lane(&Method::POST, "/sessions"), None);
    }
}
