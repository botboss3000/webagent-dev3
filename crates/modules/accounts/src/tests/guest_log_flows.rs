//! The guest creation log: daily caps counted from it, refusals recorded, pruning to daily
//! counts, the administrator's view, and the ended sign-in sweep.
use super::*;
use crate::guest_log::GuestAttempt;
use crate::{GuestRefusal, GuestTarget, RequestLimits};
use axum::http::HeaderMap;
use std::net::IpAddr;

fn target(agent: &str, tier_ceiling: Option<u32>, own_cap: Option<u32>) -> GuestTarget {
    GuestTarget {
        agent: agent.into(),
        tier_ceiling,
        own_cap,
        app_wide: false,
        retention_days: 30,
    }
}

async fn admit(
    repo: &Repository<'_, &Codec>,
    limits: &RequestLimits,
    target: &GuestTarget,
    client: IpAddr,
    browser: Option<&str>,
    now: u64,
) -> std::result::Result<i64, GuestRefusal> {
    let headers = HeaderMap::new();
    let attempt = GuestAttempt {
        client,
        via_edge: false,
        browser,
        via: "app",
        site: None,
        headers: &headers,
    };
    repo.admit_guest(limits, target, &attempt, now)
        .await
        .unwrap()
}

fn elsewhere(n: u8) -> IpAddr {
    IpAddr::from([198, 51, 100, n])
}

#[tokio::test]
async fn new_guests_count_per_agent_address_browser_and_app_and_refusals_count_nothing() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let limits = RequestLimits {
        guests_per_address_per_day: 4,
        guests_per_browser_per_day: 2,
        app_guests_per_day: 3,
        ..RequestLimits::default()
    };
    let here = IpAddr::from([192, 0, 2, 1]);
    // The agent's own cap: the third guest finds it busy, whoever asks.
    let small = target("small", Some(2), None);
    for n in 1..=2 {
        assert!(admit(&repo, &limits, &small, elsewhere(n), None, 10)
            .await
            .is_ok());
    }
    let busy = admit(&repo, &limits, &small, elsewhere(3), None, 10).await;
    assert_eq!(busy, Err(GuestRefusal::AgentBusy));
    assert_eq!(
        busy.unwrap_err().answer().1,
        "This agent is busy, try later"
    );
    assert_eq!(repo.guests_admitted("small", 10).await.unwrap(), 2);
    // A cap of zero takes no guests at all.
    let closed = target("closed", Some(0), None);
    let refused = admit(&repo, &limits, &closed, elsewhere(4), None, 10).await;
    assert_eq!(refused, Err(GuestRefusal::AgentBusy));
    // Per browser: two a day; the busy refusal above spent nothing of the address's four.
    let open = target("open", None, Some(100));
    for _ in 0..2 {
        assert!(admit(&repo, &limits, &open, here, Some("b1"), 10)
            .await
            .is_ok());
    }
    let refused = admit(&repo, &limits, &open, here, Some("b1"), 10).await;
    assert_eq!(refused, Err(GuestRefusal::Browser));
    // Per address: four a day over all agents and browsers.
    for _ in 0..2 {
        assert!(admit(&repo, &limits, &open, here, Some("b2"), 10)
            .await
            .is_ok());
    }
    let refused = admit(&repo, &limits, &small, here, Some("b3"), 10).await;
    assert_eq!(refused, Err(GuestRefusal::AgentBusy));
    let refused = admit(&repo, &limits, &open, here, Some("b3"), 10).await;
    assert_eq!(refused, Err(GuestRefusal::Address));
    assert_eq!(refused.unwrap_err().answer().0.as_u16(), 429);
    // The app-wide total counts only administrators' agents; other owners' agents go on.
    let onboarding = GuestTarget {
        app_wide: true,
        ..target("shared_default", None, None)
    };
    for n in 10..13 {
        assert!(admit(&repo, &limits, &onboarding, elsewhere(n), None, 10)
            .await
            .is_ok());
    }
    let refused = admit(&repo, &limits, &onboarding, elsewhere(20), None, 10).await;
    assert_eq!(refused, Err(GuestRefusal::AppWide));
    assert!(admit(&repo, &limits, &open, elsewhere(20), None, 10)
        .await
        .is_ok());
    // The counts are the stored log: a fresh repository over the same database (a restarted
    // API) still finds the agent busy.
    let restarted = Repository::new(&f.pool, &f.app, &f.codec);
    let busy = admit(&restarted, &limits, &small, elsewhere(30), None, 20).await;
    assert_eq!(busy, Err(GuestRefusal::AgentBusy));
    // A day later every count is fresh.
    let next_day = 10 + 86_400;
    assert!(admit(&repo, &limits, &small, here, Some("b1"), next_day)
        .await
        .is_ok());
    assert_eq!(repo.guests_admitted("small", next_day).await.unwrap(), 1);
}

#[tokio::test]
async fn visitors_of_outside_agents_have_a_cap_of_their_own() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let limits = RequestLimits {
        guests_per_address_per_day: 1,
        guests_per_browser_per_day: 1,
        app_guests_per_day: 1,
        ..RequestLimits::default()
    };
    let agent = GuestTarget {
        app_wide: true,
        ..target("busy", None, None)
    };
    let headers = HeaderMap::new();
    let attempt = GuestAttempt {
        client: elsewhere(1),
        via_edge: false,
        browser: Some("b"),
        via: "outside",
        site: None,
        headers: &headers,
    };
    // One address and browser, three guests: only the agent's number counts.
    for _ in 0..3 {
        let entry = repo.admit_outside_guest(3, &agent, &attempt, 10);
        let entry = entry.await.unwrap().unwrap();
        repo.guest_entry_created(entry, "visitor").await.unwrap();
    }
    let refused = repo.admit_outside_guest(3, &agent, &attempt, 10).await;
    assert_eq!(refused.unwrap(), Err(GuestRefusal::AgentBusy));
    let closed = target("closed", None, None);
    let none = repo.admit_outside_guest(0, &closed, &attempt, 10);
    assert_eq!(none.await.unwrap(), Err(GuestRefusal::AgentBusy));
    // They used up nothing of the app's and widgets' guests, and those nothing of theirs.
    assert_eq!(repo.guests_admitted("busy", 10).await.unwrap(), 0);
    let app = admit(&repo, &limits, &agent, elsewhere(1), Some("b"), 10).await;
    assert!(app.is_ok());
    let more = repo.admit_outside_guest(4, &agent, &attempt, 10).await;
    assert!(more.unwrap().is_ok());

    let log = repo.guest_creations(1, 50, false, 10).await.unwrap();
    assert_eq!(log["outcomes"]["admitted_outside"], 4);
    assert_eq!(log["outcomes"]["admitted"], 1);
    let named = log["entries"].as_array().unwrap().iter();
    assert_eq!(named.filter(|one| one["user_id"] == "visitor").count(), 3);
    let refusals = repo.guest_creations(1, 50, true, 10).await.unwrap();
    assert_eq!(refusals["entries"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn refusals_are_recorded_and_repeats_within_an_hour_share_one_entry() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let limits = RequestLimits::default();
    let closed = target("closed", Some(0), None);
    for at in [100, 200, 300] {
        let refused = admit(&repo, &limits, &closed, elsewhere(1), Some("b"), at).await;
        assert_eq!(refused, Err(GuestRefusal::AgentBusy));
    }
    // Another browser is its own entry; so is the same one after an hour without a retry.
    admit(&repo, &limits, &closed, elsewhere(1), Some("c"), 400)
        .await
        .unwrap_err();
    admit(
        &repo,
        &limits,
        &closed,
        elsewhere(1),
        Some("b"),
        300 + 3_601,
    )
    .await
    .unwrap_err();
    let view = repo.guest_creations(1, 50, true, 4_000).await.unwrap();
    let entries = view["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    let first = entries.last().unwrap();
    assert_eq!(
        (first["repeats"].as_i64(), first["last_at"].as_i64()),
        (Some(3), Some(300))
    );
    assert_eq!(first["outcome"], "agent_busy");
    assert_eq!(first["browser_id"], "b");
    assert_eq!(view["outcomes"]["agent_busy"], 5);
    // No row holds the address or browser id in the clear.
    let plain: Vec<(Vec<u8>, Option<Vec<u8>>)> =
        sqlx::query_as("SELECT address_key,browser_key FROM guest_creations")
            .fetch_all(&f.app)
            .await
            .unwrap();
    for (address, browser) in plain {
        assert_eq!(address.len(), 32);
        assert!(!String::from_utf8_lossy(&address).contains("198.51"));
        assert_ne!(browser.as_deref(), Some(&b"b"[..]));
    }
}

#[tokio::test]
async fn the_view_names_the_guest_and_finds_repeated_networks_and_browsers() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let limits = RequestLimits::default();
    let open = target("open", None, None);
    let mut headers = HeaderMap::new();
    headers.insert("user-agent", "FixtureBrowser/1".parse().unwrap());
    headers.insert("accept-language", "en-NZ".parse().unwrap());
    headers.insert("cf-ipcountry", "NZ".parse().unwrap());
    let attempt = |client, browser| GuestAttempt {
        client,
        via_edge: true,
        browser: Some(browser),
        via: "widget",
        site: Some("https://site.test"),
        headers: &headers,
    };
    let entry = repo
        .admit_guest(&limits, &open, &attempt(elsewhere(1), "b1"), 10)
        .await
        .unwrap()
        .unwrap();
    repo.guest_entry_created(entry, "guest_fixture")
        .await
        .unwrap();
    repo.admit_guest(&limits, &open, &attempt(elsewhere(2), "b1"), 20)
        .await
        .unwrap()
        .unwrap();
    repo.admit_guest(
        &limits,
        &open,
        &attempt(IpAddr::from([203, 0, 113, 5]), "b2"),
        30,
    )
    .await
    .unwrap()
    .unwrap();
    let view = repo.guest_creations(7, 10, false, 100).await.unwrap();
    let entries = view["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    let oldest = &entries[2];
    assert_eq!(oldest["user_id"], "guest_fixture");
    assert_eq!(oldest["country"], "NZ");
    assert_eq!(oldest["site"], "https://site.test");
    assert_eq!(oldest["user_agent"], "FixtureBrowser/1");
    assert_eq!(view["outcomes"]["admitted"], 3);
    // Two addresses of one /24 network and one browser id over two addresses; single
    // entries are no pattern.
    let networks = view["networks"].as_array().unwrap();
    assert_eq!(networks.len(), 1);
    assert_eq!(networks[0]["sample"]["network"], "198.51.100.0/24");
    assert_eq!(
        (
            networks[0]["addresses"].as_i64(),
            networks[0]["browsers"].as_i64()
        ),
        (Some(2), Some(1))
    );
    let browsers = view["browsers"].as_array().unwrap();
    assert_eq!(browsers.len(), 1);
    assert_eq!(browsers[0]["sample"]["browser_id"], "b1");
    assert_eq!(browsers[0]["networks"], 1);
}

#[tokio::test]
async fn detail_older_than_the_log_days_becomes_daily_counts_in_bounded_batches() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let limits = RequestLimits {
        guests_per_address_per_day: 100_000,
        ..RequestLimits::default()
    };
    let open = target("open", None, Some(100_000));
    const DAY: u64 = 86_400;
    let old = 5 * DAY;
    let total = crate::guest_log::PRUNE_BATCH as u64 + 3;
    for n in 0..total {
        admit(&repo, &limits, &open, elsewhere(1), None, old + n)
            .await
            .unwrap();
    }
    let closed = target("closed", Some(0), None);
    admit(&repo, &limits, &closed, elsewhere(1), None, old)
        .await
        .unwrap_err();
    admit(&repo, &limits, &closed, elsewhere(1), None, old + 1)
        .await
        .unwrap_err();
    admit(&repo, &limits, &open, elsewhere(1), None, 100 * DAY)
        .await
        .unwrap();
    // Two days of detail at day 100: everything from day 5 goes, a batch per pass.
    let now = 100 * DAY;
    let first = repo.prune_guest_log(2, 730, now).await.unwrap();
    assert_eq!(first, crate::guest_log::PRUNE_BATCH as u64);
    let second = repo.prune_guest_log(2, 730, now).await.unwrap();
    assert_eq!(second, 4);
    assert_eq!(repo.prune_guest_log(2, 730, now).await.unwrap(), 0);
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM guest_creations")
        .fetch_one(&f.app)
        .await
        .unwrap();
    assert_eq!(left, 1);
    let days: Vec<(i64, String, String, i64)> =
        sqlx::query_as("SELECT day,agent,outcome,attempts FROM guest_creation_days ORDER BY agent")
            .fetch_all(&f.app)
            .await
            .unwrap();
    assert_eq!(
        days,
        vec![
            (5, "closed".into(), "agent_busy".into(), 2),
            (5, "open".into(), "admitted".into(), total as i64),
        ]
    );
    // The view counts both: the detail left and the daily counts.
    let view = repo.guest_creations(365, 10, false, now).await.unwrap();
    assert_eq!(view["outcomes"]["admitted"], total + 1);
    assert_eq!(view["outcomes"]["agent_busy"], 2);
    assert_eq!(view["entries"].as_array().unwrap().len(), 1);
    // Daily counts go after their own days.
    assert_eq!(repo.prune_guest_log(2, 30, now).await.unwrap(), 2);
}

#[tokio::test]
async fn the_sign_in_sweep_removes_only_ended_sign_in_records_in_steps() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let user = f.active("sweep-owner").await;
    let mut ended = Vec::new();
    for at in [100, 200, 300] {
        let issued = repo.fixture_session(&user, at, "browser").await.unwrap();
        ended.push(issued);
    }
    // Past the end of any sign-in length the fixture can give.
    let now = 9_000_000;
    let live = repo.fixture_session(&user, now, "browser").await.unwrap();
    // Another `auth:` document is never a sign-in record.
    sqlx::query("INSERT INTO docs(key,value) VALUES('auth:registration_policy',?)")
        .bind(f.codec.seal(&json!({"expires":1})).unwrap())
        .execute(&f.pool)
        .await
        .unwrap();
    let mut after = String::new();
    let mut deleted = 0;
    let mut steps = 0;
    loop {
        let (gone, next) = repo.prune_ended_sign_ins(&after, 2, now).await.unwrap();
        deleted += gone;
        steps += 1;
        match next {
            Some(key) => after = key,
            None => break,
        }
    }
    assert_eq!(deleted, 3);
    assert!(steps >= 2);
    let left: Vec<String> = sqlx::query_scalar("SELECT key FROM docs WHERE key LIKE 'auth:%'")
        .fetch_all(&f.pool)
        .await
        .unwrap();
    assert_eq!(left.len(), 2);
    assert!(left.contains(&"auth:registration_policy".to_owned()));
    assert!(repo
        .authenticate_session(&live.token, now, RegistrationMode::Open)
        .await
        .unwrap()
        .is_some());
}

/// The detail is written after its entry, so a crash can leave an entry without it, and entries of
/// earlier releases hold theirs themselves. Both are listed, and both count toward the caps.
#[tokio::test]
async fn entries_are_listed_without_detail_and_with_detail_of_their_own() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let limits = RequestLimits::default();
    let open = target("open", Some(3), None);
    let mut entries = Vec::new();
    for _ in 0..3 {
        entries.push(
            admit(&repo, &limits, &open, elsewhere(1), Some("b"), 10)
                .await
                .unwrap(),
        );
    }
    let sealed: Vec<u8> = sqlx::query_scalar("SELECT value FROM guest_creations WHERE id=?")
        .bind(entries[0])
        .fetch_one(&f.app)
        .await
        .unwrap();
    assert_eq!(
        f.codec.unseal_app(&sealed).unwrap(),
        json!({}),
        "no detail here"
    );
    sqlx::query("DELETE FROM guest_details WHERE entry<>?")
        .bind(entries[2])
        .execute(&f.pool)
        .await
        .unwrap();
    sqlx::query("UPDATE guest_creations SET value=? WHERE id=?")
        .bind(f.codec.seal_app(&json!({"address": "earlier"})).unwrap())
        .bind(entries[1])
        .execute(&f.app)
        .await
        .unwrap();
    let view = repo.guest_creations(1, 50, false, 10).await.unwrap();
    let addresses: Vec<_> = view["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["address"].as_str())
        .collect();
    assert_eq!(addresses, [Some("198.51.100.1"), Some("earlier"), None]);
    let refused = admit(&repo, &limits, &open, elsewhere(2), None, 10).await;
    assert_eq!(refused, Err(GuestRefusal::AgentBusy));
    // Detail goes by its own time, also when its entry is gone already.
    sqlx::query("DELETE FROM guest_creations")
        .execute(&f.app)
        .await
        .unwrap();
    repo.prune_guest_log(2, 730, 10 * 86_400).await.unwrap();
    let left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM guest_details")
        .fetch_one(&f.pool)
        .await
        .unwrap();
    assert_eq!(left, 0);
}

/// A detail that cannot be written changes no decision, and a group shows its newest entry that
/// has detail.
#[tokio::test]
async fn a_failed_detail_keeps_the_decision_and_the_groups_sample() {
    let f = Fixture::new().await;
    let repo = f.repo();
    let limits = RequestLimits::default();
    let open = target("open", Some(2), None);
    let first = admit(&repo, &limits, &open, elsewhere(1), Some("b"), 10).await;
    assert!(first.is_ok());
    sqlx::raw_sql(
        "CREATE TRIGGER detail_fails BEFORE INSERT ON guest_details \
         BEGIN SELECT RAISE(ABORT,'test detail'); END",
    )
    .execute(&f.pool)
    .await
    .unwrap();
    let second = admit(&repo, &limits, &open, elsewhere(1), Some("b"), 20).await;
    assert!(second.is_ok());
    let third = admit(&repo, &limits, &open, elsewhere(1), Some("b"), 30).await;
    assert_eq!(third, Err(GuestRefusal::AgentBusy));
    let view = repo.guest_creations(1, 50, false, 30).await.unwrap();
    assert_eq!(view["entries"].as_array().unwrap().len(), 3);
    assert_eq!(view["networks"][0]["sample"]["network"], "198.51.100.0/24");
    assert_eq!(view["browsers"][0]["sample"]["browser_id"], "b");
}
