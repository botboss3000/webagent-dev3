//! Which websites the Browser page opens for a person with an agent (docs/browser-page.md, "Which
//! websites open"): Browser Control's settings and the sites the person allowed for a while. The
//! page keeps to them itself; the visits it marks as such are checked here once more. For a visitor
//! every request is checked, marked or not ([`crate::visitors`]).
use crate::hop::{own_hosts, Ask};
use crate::{admitted, person, visitors, Asker, Caller, ABILITY};
use axum::extract::Extension;
use axum::http::HeaderMap;
use axum::Json;
use serde_json::{json, Value};
use webagent_access::browser_choice::may_move;
use webagent_access::identity::CredentialKind;
use webagent_app_state::App;
use webagent_browser::visitors::Purpose;
use webagent_browser::{any_site, grants, named_sites, page, site_allowed, unrestricted, OwnSites};
use webagent_host_core::{now, ApiError};
use webagent_store_host::store::StoreExt;

/// The most chats a visit may name: those with a tab (the page keeps 20) and the one that is open.
const MAX_CHATS: usize = 21;

/// The sites for `user` with `agent` in the conversations `chats`. Their grants are in the
/// person's own store, so a chat of somebody else gives nothing. Not for visitors.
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

/// Whether the page of `user`, a person with an account, may open `url` with `agent` now.
///
/// # Errors
/// When a record cannot be read; callers treat that as no.
pub async fn page_opens(
    app: &App,
    user: &str,
    agent: &str,
    chats: &[&str],
    url: &str,
) -> anyhow::Result<bool> {
    Ok(verdict(&sites(app, user, agent, chats).await?, url, false))
}

/// `{session}` (none: no chat is open) → `{unrestricted, sites, blocked, sign_ins}`: what the page's
/// address bar offers, which visits it stops and whether the agent may go on in the server browser,
/// so that a sign-in can be worth saving (docs/browser-sign-ins.md). For a visitor also `visitor: true`: nothing but the
/// listed addresses loads.
pub(crate) async fn rules(
    Extension(app): Caller,
    headers: HeaderMap,
    Json(input): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let asker = admitted(&app, &headers).await?;
    let chat = match input["session"].as_str() {
        None | Some("") => None,
        Some(_) => Some(crate::work::text(&input, "session", 64)?),
    };
    if asker.visitor {
        let lists =
            visitors::visitor_sites(&app.store, &asker.user, &asker.agent, chat.as_slice()).await?;
        return Ok(Json(json!({"unrestricted": false, "visitor": true,
            "sites": lists.sites.allow, "blocked": lists.blocked_within()})));
    }
    let sites = sites(&app, &asker.user, &asker.agent, chat.as_slice()).await?;
    let in_app = person(&app)?.kind == CredentialKind::Person;
    let abilities = app.store.for_agent(&asker.agent).await?;
    let abilities = abilities.agent_abilities_for(&asker.agent).await?;
    Ok(Json(json!({"unrestricted": any_site(&sites.allow),
        "sites": named_sites(&sites.allow), "blocked": sites.block,
        "sign_ins": in_app && may_move(&abilities)})))
}

/// Whether `ask` says that it opens a page: the engine's mark, or the headers a browser sends with
/// a page.
fn visits(ask: &Ask) -> bool {
    ask.headers.iter().any(|(name, value)| {
        let has = |part: &str| value.to_ascii_lowercase().contains(part);
        match name.to_ascii_lowercase().as_str() {
            "upgrade-insecure-requests" => true,
            "sec-fetch-dest" => has("document"),
            // What browsers send for a page; a page's own request for a piece of HTML does not.
            "accept" => has("text/html") && has("application/xhtml+xml"),
            _ => false,
        }
    })
}

/// Whether `ask` may be sent. For a visitor its address decides, and what the page says about its
/// request can only close more. For everybody else the opening of a page carries a mark of the
/// engine; the page's own files do not, and load from anywhere. A part of a page (`frame`) may come
/// from another website, but not from a blocked one. That trusts what the page says.
pub(crate) async fn may_ask(app: &App, asker: &Asker, ask: &Ask) -> anyhow::Result<bool> {
    let chats: Vec<&str> = ask.chats.iter().map(String::as_str).collect();
    if asker.visitor {
        let purpose = if visits(ask) && !ask.frame {
            Purpose::Page
        } else {
            Purpose::Part
        };
        let (user, agent) = (&asker.user, &asker.agent);
        return visitors::may_ask(&app.store, user, agent, &chats, &ask.url, purpose).await;
    }
    let marked = ask
        .headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("upgrade-insecure-requests"));
    if !marked {
        return Ok(true);
    }
    let sites = sites(app, &asker.user, &asker.agent, &chats).await?;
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
