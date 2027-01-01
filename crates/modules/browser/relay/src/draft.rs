//! This app in the browser inside the app, while the agent checks its own draft there
//! (docs/live-preview.md, "What the agent can open while it checks its draft"). It is the only time
//! the app's own address opens, and only as the draft check's view-only sign-in, which stays on the
//! server: the page's own cookies and credentials are dropped, and it gets none back.
use crate::hop::Ask;
use crate::Asker;
use axum::http::header;
use webagent_access::identity::{CredentialKind, Identity};
use webagent_app_state::App;
use webagent_browser::page;
use webagent_host_core::now;
use webagent_store_host::store::StoreExt;

/// The request headers that go on; everything that could carry a right or name a client stays here.
const SENT: [&str; 8] = [
    "accept",
    "accept-language",
    "cache-control",
    "if-modified-since",
    "if-none-match",
    "last-event-id",
    "range",
    "user-agent",
];

/// Whether `url` is this app, whose hosts are `own`.
pub(crate) fn is_app(url: &reqwest::Url, own: &[String]) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url
            .host_str()
            .is_some_and(|host| own.iter().any(|name| name == host))
}

/// The sign-in of the draft the agent checks in `asker`'s browser now; only for the person in the
/// app themselves.
pub(crate) async fn sign_in(
    app: &App,
    caller: Option<&Identity>,
    asker: &Asker,
) -> anyhow::Result<Option<String>> {
    if asker.visitor || caller.is_none_or(|caller| caller.kind != CredentialKind::Person) {
        return Ok(None);
    }
    let draft = app
        .store
        .get(&page::draft(&asker.user, &asker.agent))
        .await?;
    Ok(draft
        .filter(|draft| draft["expires_at"].as_u64().is_some_and(|end| end > now()))
        .and_then(|draft| draft["cookie"].as_str().map(str::to_owned)))
}

/// `ask` as it goes to the app signed in with `token`, or `None` for anything but reading.
pub(crate) fn asked(mut ask: Ask, token: &str) -> Option<Ask> {
    if !matches!(ask.method.as_str(), "GET" | "HEAD") {
        return None;
    }
    ask.headers
        .retain(|(name, _)| SENT.contains(&name.to_ascii_lowercase().as_str()));
    ask.headers.push((
        header::COOKIE.as_str().to_owned(),
        format!("v3_session={token}"),
    ));
    Some(ask)
}

/// Where the app answers on this computer: the address it listens at (`listen`), with the path and
/// query of `url`.
pub(crate) fn here(url: &reqwest::Url, listen: Option<&str>) -> Option<reqwest::Url> {
    let port: u16 = match listen {
        Some(listen) => listen.rsplit_once(':')?.1.parse().ok()?,
        None => 8080,
    };
    let mut at = reqwest::Url::parse("http://127.0.0.1/").ok()?;
    at.set_port(Some(port)).ok()?;
    at.set_path(url.path());
    at.set_query(url.query());
    Some(at)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    #[test]
    fn only_reads_go_on_and_only_with_the_draft_sign_in() {
        let ask = |method: &str| -> Ask {
            serde_json::from_value(json!({"method":method,"url":"","headers":[
                ["Cookie","v3_session=mine"],["authorization","Bearer x"],["x-csrf-token","c"],
                ["cf-connecting-ip","1.2.3.4"],["Accept","text/html"]]}))
            .unwrap()
        };
        let sent = asked(ask("GET"), "draft").unwrap();
        assert_eq!(
            sent.headers,
            [
                ("Accept".to_owned(), "text/html".to_owned()),
                ("cookie".to_owned(), "v3_session=draft".to_owned())
            ]
        );
        for method in ["POST", "PUT", "PATCH", "DELETE", "OPTIONS"] {
            assert!(asked(ask(method), "draft").is_none(), "{method}");
        }
    }

    #[test]
    fn the_app_is_only_its_own_https_address_and_is_asked_on_this_computer() {
        let own = ["app.example".to_owned()];
        let is = |url: &str| is_app(&url.parse().unwrap(), &own);
        assert!(is("https://app.example/app?tab=builds"));
        for other in [
            "http://app.example/",
            "https://app.example:8443/",
            "https://x.app.example/",
            "https://app.example.evil.example/",
        ] {
            assert!(!is(other), "{other}");
        }
        let url = "https://app.example/app?tab=builds#/x".parse().unwrap();
        assert_eq!(
            here(&url, Some("0.0.0.0:9000")).unwrap().as_str(),
            "http://127.0.0.1:9000/app?tab=builds"
        );
        assert_eq!(here(&url, None).unwrap().port(), Some(8080));
    }
}
