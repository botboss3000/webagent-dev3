//! Where somebody who joined a chat by a link made on a website goes on: the page of that website
//! the agent's owner chose (docs/shared-conversations.md, "Back to the website").
use crate::guest_rules::guest_target;
use crate::*;
use access::widget_trial::{WidgetState, Widgets};

/// Longest address of a return page.
const LONGEST_PAGE: usize = 512;

/// Whether `page` is an address on the website `origin`.
fn is_on(page: &str, origin: &str) -> bool {
    !origin.is_empty()
        && page
            .strip_prefix(origin)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?']))
}

/// Whether every page is on one of the `allowed` websites, at most one for each, without a
/// fragment: the way back adds its own.
#[must_use]
pub fn valid(pages: &[String], allowed: &[String]) -> bool {
    pages.iter().all(|page| {
        page.len() <= LONGEST_PAGE
            && !page
                .chars()
                .any(|c| c == '#' || c.is_whitespace() || c.is_control())
            && allowed.iter().any(|origin| is_on(page, origin))
    }) && allowed
        .iter()
        .all(|origin| pages.iter().filter(|page| is_on(page, origin)).count() <= 1)
}

/// The page saved for `origin` while the agent's widget is on and that website still allowed.
fn saved_page(config: &Value, origin: &str) -> Option<String> {
    let listed = |key: &str| config[key].as_array().into_iter().flatten();
    if config["enabled"] != true || !listed("allowed_origins").any(|o| o == origin) {
        return None;
    }
    listed("return_pages")
        .filter_map(Value::as_str)
        .find(|page| is_on(page, origin))
        .map(str::to_owned)
}

/// Where `user` may go on after joining a chat of `agent` by a link made on `origin`. `None`
/// when the owner chose no page there, or Connect in that website's chat would refuse them.
pub async fn page_for(
    app: &App,
    user: &str,
    agent: &str,
    origin: &str,
) -> std::result::Result<Option<String>, ApiError> {
    if origin.is_empty() {
        return Ok(None);
    }
    let settings = app
        .store
        .for_agent(agent)
        .await?
        .get(&format!("agent:{agent}:embed"))
        .await?
        .unwrap_or_default();
    let Some(page) = saved_page(&settings["config"], origin) else {
        return Ok(None);
    };
    let live = app.store.live_access(user, agent).await?;
    let role = live.principal.role;
    // A guest of other accounts than the agent's has no record here either, and is not new.
    let new_here = live.blocked.is_none()
        && role == access::Role::Guest
        && !live.principal.test_account
        && new_to(app, user, agent).await?;
    if !(live.admitted() || new_here) || role == access::Role::Administrator {
        return Ok(None);
    }
    if !widget_state(app, &live.agent_owner_id, live.owner_tier.as_ref())
        .await?
        .serves()
    {
        return Ok(None);
    }
    if role == access::Role::Guest
        && (new_here || live.capability_level.id == "visitor")
        && guest_target(app, agent, false).await?.is_none()
    {
        return Ok(None);
    }
    Ok(Some(page))
}

/// Whether nothing is recorded yet of `user` with `agent`: an invitation makes a guest who is in
/// the chat only, and Connect then makes them the agent's visitor. Somebody blocked or removed has
/// a record.
async fn new_to(app: &App, user: &str, agent: &str) -> anyhow::Result<bool> {
    let scoped = app.store.for_agent(agent).await?;
    let repository = scoped.access_repository();
    Ok(repository.agent_membership(user, agent).await?.is_none())
}

/// The owner's widget state from their effective `tier` (`None`: unreadable, never serves).
/// Only a trial tier reads the trial start: one plain indexed read, no decryption.
pub async fn widget_state(
    app: &App,
    owner: &str,
    tier: Option<&access::Tier>,
) -> anyhow::Result<WidgetState> {
    let Some(tier) = tier else {
        return Ok(WidgetState::NotIncluded);
    };
    let started = if tier.owner_limits.widgets() == Widgets::Trial {
        app.store
            .accounts_repository()
            .widget_trial_started(owner)
            .await?
    } else {
        None
    };
    Ok(WidgetState::of(&tier.owner_limits, started, now()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(items: &[&str]) -> Vec<String> {
        items.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn a_return_page_is_on_an_allowed_website_and_one_for_each() {
        let allowed = list(&["https://shop.example", "http://localhost:8765"]);
        for good in [
            &[][..],
            &["https://shop.example"],
            &[
                "https://shop.example/help?from=chat",
                "http://localhost:8765/",
            ],
        ] {
            assert!(valid(&list(good), &allowed), "{good:?}");
        }
        for wrong in [
            &["https://shop.example.evil.test/"][..],
            &["https://shop.example@evil.test/"],
            &["https://shop.example:444/"],
            &["https://other.example/"],
            &["/help"],
            &["https://shop.example/#help"],
            &["https://shop.example/a b"],
            &["https://shop.example/a", "https://shop.example/b"],
        ] {
            assert!(!valid(&list(wrong), &allowed), "{wrong:?}");
        }
        assert!(!valid(&list(&["https://shop.example"]), &[]));
    }

    #[test]
    fn a_page_counts_only_while_its_website_is_allowed_and_the_widget_on() {
        let mut config = json!({
            "enabled": true,
            "allowed_origins": ["https://shop.example"],
            "return_pages": ["https://shop.example/help"],
        });
        let shop = |config: &Value| saved_page(config, "https://shop.example");
        assert_eq!(shop(&config).as_deref(), Some("https://shop.example/help"));
        assert_eq!(saved_page(&config, "https://other.example"), None);
        config["enabled"] = json!(false);
        assert_eq!(shop(&config), None);
        config["enabled"] = json!(true);
        config["allowed_origins"] = json!([]);
        assert_eq!(shop(&config), None);
    }
}
