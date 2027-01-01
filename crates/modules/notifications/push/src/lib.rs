//! Browser notifications on a person's own devices (Web Push): the server key and its signed
//! tokens ([`keys`]), message encryption ([`crypto`]), the push-address rules ([`address`]),
//! the outgoing request ([`send`]), the routes ([`routes`]), the list of requests for staff, the
//! side menu's unread counts, what agents did for the Notifications page ([`news`], [`news_routes`])
//! and the sender with its hourly clean-up ([`sender`]). The device records and live
//! settings live in `webagent_notifications::push`, which the sign-in code also uses.
//!
//! Built apart from `webagent-notifications` (which `accounts` and `host-core` depend on), with
//! its own routers, so the root package compiles none of it. The design and its state are in
//! `docs/push-notifications.md`.
pub mod address;
mod counts;
pub mod crypto;
pub mod device_name;
pub mod keys;
mod news;
mod news_routes;
pub mod routes;
pub mod send;
pub mod sender;
mod staff_requests;

pub use routes::{admin_router, public_router, router};
pub use sender::start;

/// This installation's public address, from `V3_PUBLIC_ORIGIN`: https only, as an origin
/// (`https://host`). `None` when it is not set or not https: notifications are then not
/// available. Never the built-in default public address, which belongs to another server.
#[must_use]
pub fn public_origin() -> Option<String> {
    https_origin(&std::env::var("V3_PUBLIC_ORIGIN").ok()?)
}

/// The origin of an https address with a host name and no user name or password.
fn https_origin(text: &str) -> Option<String> {
    let url = reqwest::Url::parse(text.trim()).ok()?;
    (url.scheme() == "https"
        && url.domain().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.origin().ascii_serialization())
}

/// The address a notification opens: the app, or one chat or page in it, marked `from=push`. The only
/// place that builds it, so accounts whose app lives at another page change only this.
#[must_use]
pub fn app_address(origin: &str, chat: Option<&str>, page: Option<&str>) -> String {
    let Ok(mut url) = reqwest::Url::parse(origin).and_then(|origin| origin.join("/app")) else {
        return format!("{origin}/app?from=push");
    };
    {
        let mut query = url.query_pairs_mut();
        if let Some(chat) = chat {
            query.append_pair("session_id", chat);
        }
        query.append_pair("from", "push");
    }
    url.set_fragment(page);
    url.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_https_public_address_counts() {
        assert_eq!(
            https_origin("https://app.example/"),
            Some("https://app.example".into())
        );
        assert_eq!(
            https_origin(" https://app.example:8443 "),
            Some("https://app.example:8443".into())
        );
        for refused in [
            "",
            "http://app.example",
            "https://10.0.0.5",
            "app.example",
            concat!("https://", "someone", "@", "app.example"),
        ] {
            assert_eq!(https_origin(refused), None, "{refused}");
        }
    }

    #[test]
    fn notifications_open_the_app_one_chat_or_one_page() {
        assert_eq!(
            app_address("https://app.example", None, None),
            "https://app.example/app?from=push"
        );
        assert_eq!(
            app_address("https://app.example", Some("2f0c-11"), None),
            "https://app.example/app?session_id=2f0c-11&from=push"
        );
        assert_eq!(
            app_address("https://app.example", Some("a&b=c"), None),
            "https://app.example/app?session_id=a%26b%3Dc&from=push"
        );
        assert_eq!(
            app_address("https://app.example", None, Some("/notifications/c1")),
            "https://app.example/app?from=push#/notifications/c1"
        );
    }
}
