//! Which websites the Browser page opens for a person with an agent (docs/browser-page.md, "Which
//! websites open"): Browser Control's settings and the sites the person allowed for a while. The
//! page keeps to them itself; the visits it marks as such are checked here once more.
use crate::hop::{own_hosts, Ask};
use crate::{admitted, agent_of, Caller, ABILITY};
use axum::extract::Extension;
use axum::http::HeaderMap;
use axum::Json;
use serde_json::{json, Value};
use webagent_app_state::App;
use webagent_browser::{any_site, grants, named_sites, page, site_allowed, unrestricted, OwnSites};
use webagent_host_core::{now, ApiError};
use webagent_store_host::store::StoreExt;

/// The most chats a visit may name: those with a tab (the page keeps 20) and the one that is open.
const MAX_CHATS: usize = 21;

/// The sites for `user` with `agent` in the conversations `chats`. Their grants are in the
/// person's own store, so a chat of somebody else gives nothing. Visitors never get this far
/// ([`crate::available`]).
async fn sites(app: &App, user: &str, agent: &str, chats: &[&str]) -> anyhow::Result<OwnSites> {
    let of_agent = app.store.for_agent(agent).await?;
    let settings = &of_agent.agent_abilities_for(agent).await?["settings"][ABILITY];
    let own = app.store.for_user(user).await?;
    let mut keys = vec![grants::agent_key(agent)];
    keys.extend(
        chats
            .iter()
            .take(MAX_CHATS)
            .map(|chat| grants::chat_key(chat)),
    );
    let mut allowed = Vec::new();
    for key in keys {
        let live = grants::live(own.get(&key).await?, now());
        allowed.extend(live.into_iter().map(|(host, _)| host));
    }
    let any = unrestricted(settings, false);
    Ok(page::sites(settings, &own_hosts(), allowed, any))
}

/// `{session}` (none: no chat is open) → `{unrestricted, sites, blocked}`: what the page's address
/// bar offers and which visits it stops.
pub(crate) async fn rules(
    Extension(app): Caller,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let user = admitted(&app, &headers).await?;
    let chat = match input["session"].as_str() {
        None | Some("") => None,
        Some(_) => Some(crate::work::text(&input, "session", 64)?),
    };
    let sites = sites(&app, &user, agent_of(&headers)?, chat.as_slice()).await?;
    Ok(Json(json!({"unrestricted": any_site(&sites.allow),
        "sites": named_sites(&sites.allow), "blocked": sites.block})))
}

/// Whether `ask` may be sent. The opening of a page carries a mark of the engine; the page's own
/// files do not, and load from anywhere. A part of a page (`frame`) may come from another website,
/// but not from a blocked one. This trusts what the page says about its request.
pub(crate) async fn may_visit(
    app: &App,
    user: &str,
    agent: &str,
    ask: &Ask,
) -> anyhow::Result<bool> {
    let visit = ask
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("upgrade-insecure-requests"));
    if !visit {
        return Ok(true);
    }
    let chats: Vec<&str> = ask.chats.iter().map(String::as_str).collect();
    let sites = sites(app, user, agent, &chats).await?;
    Ok(verdict(&sites, &ask.url, ask.frame))
}

fn verdict(sites: &OwnSites, url: &str, frame: bool) -> bool {
    sites.refusal(url, true).is_none() && (frame || site_allowed(url, &sites.allow))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_opens_where_it_may_and_its_parts_everywhere_but_blocked() {
        let settings = json!({"allow_sites":"shop.example","block_sites":"bad.example"});
        let sites = |any| page::sites(&settings, &[], vec!["news.example".into()], any);
        let may = |url: &str, frame, any| verdict(&sites(any), url, frame);
        assert!(may("https://www.shop.example/a", false, false));
        assert!(may("https://news.example/", false, false));
        assert!(!may("https://other.example/", false, false));
        assert!(may("https://other.example/", true, false));
        assert!(may("https://other.example/", false, true));
        for frame in [false, true] {
            for any in [false, true] {
                assert!(!may("https://www.bad.example/", frame, any));
            }
        }
    }
}
