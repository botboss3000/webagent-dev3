//! Tests of `webagent_app_access::request_limits` that need the whole app (root split AA1 kept them in the root).
#[allow(unused_imports)]
use crate::access_test_prelude::*;
#[allow(unused_imports)]
use crate::*;
#[allow(unused_imports)]
use webagent_app_access::request_limits::*;
#[cfg(test)]
mod tests {
    use super::{stream_slot, user_lane, STREAMS_PER_USER};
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
    use axum::http::Method;
    #[test]
    fn sends_and_uploads_are_the_limited_lanes() {
        assert_eq!(
            user_lane(&Method::POST, "/sessions/s1/messages"),
            Some("chat_send")
        );
        assert_eq!(user_lane(&Method::POST, "/messages"), Some("chat_send"));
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
