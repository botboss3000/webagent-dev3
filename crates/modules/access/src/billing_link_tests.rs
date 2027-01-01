//! Whose balance pays, when catalog models may start, and what billing hears of a tier change.
use super::*;
use crate::repository::{unix_now, PaidResult, PaidSource};
use crate::storage::integration_tests::{Codec, Fixture};
use crate::{AccountStatus, ADMINISTRATOR_TIER, FREE_TIER};

const NOW: u64 = 1_000_000;
const HOUR: i64 = 3_600;

fn link(switched_on: bool, state: State) -> Link {
    Link {
        switched_on,
        pause_after: 60,
        first_connected_at: Some(1),
        state: Some(state),
        ..Link::default()
    }
}

fn policy() -> Value {
    let tier = |id: &str| json!({"id":id,"revision":1,"max_sessions":10,"max_active_runs":10,"owner_limits":{}});
    let mut free = tier("free");
    free["owner_limits"]["catalog_models"] = json!(false);
    json!({"schema_version":1,"registration":"open","revision":1,
        "tier_order":["administrator","max","plus","free","anonymous"],
        "tiers":{"administrator":tier("administrator"),"max":tier("max"),"plus":tier("plus"),
            "free":free,"anonymous":tier("anonymous")}})
}

/// `tier`'s rule result under [`policy`].
fn rule(
    tier: &str,
    own: Option<bool>,
    paid_until: Option<u64>,
    link: &Link,
    switch: Option<Switch>,
) -> OwnerCatalog {
    let policy = policy();
    owner_catalog(
        PayerAccount {
            tier_id: tier,
            tiers: &crate::account_ladder::inherited(&policy, tier),
            tier: crate::account_ladder::effective(&policy, tier)
                .ok()
                .as_ref(),
            own,
            paid_until,
        },
        link,
        switch,
        NOW,
        None,
    )
}

const ON: Option<Switch> = Some(Switch {
    allowed: true,
    reason: CatalogReason::NoBalance,
});
const fn off(reason: CatalogReason) -> Option<Switch> {
    Some(Switch {
        allowed: false,
        reason,
    })
}

#[test]
fn the_rules_answer_in_their_order() {
    use CatalogReason::{BillingAway, NoBalance, NotIncluded, UsedUp};
    let never = Link::default();
    // A path that leads nowhere: switched on, never connected.
    let foreign = Link {
        switched_on: true,
        pause_after: 60,
        lost_at: Some(0),
        ..Link::default()
    };
    let off_now = link(false, State::Charging);
    let waiting = link(true, State::Waiting);
    let charging = link(true, State::Charging);
    let check = link(true, State::CheckNeeded);
    let away = Link {
        lost_at: Some(NOW as i64 - HOUR),
        ..charging.clone()
    };
    let used_up = off(UsedUp);
    for (name, tier, own, link, switch, refusal) in [
        // 1: an administrator, whatever else holds.
        ("admin", "administrator", Some(false), &away, used_up, None),
        // 2: the administrator's own setting wins over billing's switch and the tier.
        (
            "own off",
            "plus",
            Some(false),
            &charging,
            ON,
            Some(NotIncluded),
        ),
        ("own on", "free", Some(true), &charging, used_up, None),
        ("own on, off now", "free", Some(true), &off_now, None, None),
        // 3: billing's switch, only while billing is on.
        ("switch on", "free", None, &charging, ON, None),
        ("used up", "plus", None, &charging, used_up, Some(UsedUp)),
        (
            "none",
            "free",
            None,
            &charging,
            off(NoBalance),
            Some(NoBalance),
        ),
        ("switch, off now", "plus", None, &off_now, used_up, None),
        ("switch, never", "plus", None, &foreign, used_up, None),
        // 5 without billing: the tier's default.
        ("never, plus", "plus", None, &never, None, None),
        ("never, free", "free", None, &never, None, Some(NotIncluded)),
        ("foreign, plus", "plus", None, &foreign, None, None),
        ("charging, no row", "plus", None, &charging, None, None),
        // 6: the pause comes last, so only those it stops read that it is one.
        ("away, plus", "plus", None, &away, None, Some(BillingAway)),
        (
            "away, own on",
            "free",
            Some(true),
            &away,
            None,
            Some(BillingAway),
        ),
        (
            "away, own off",
            "plus",
            Some(false),
            &away,
            None,
            Some(NotIncluded),
        ),
        ("away, used up", "plus", None, &away, used_up, Some(UsedUp)),
        ("away, free", "free", None, &away, None, Some(NoBalance)),
        // 5 once billing charges: who never bought anything has no switch and is told to.
        (
            "never bought",
            "free",
            None,
            &charging,
            None,
            Some(NoBalance),
        ),
        (
            "never bought, check",
            "free",
            None,
            &check,
            None,
            Some(NoBalance),
        ),
        ("bought credit", "free", None, &charging, ON, None),
        (
            "free, waiting",
            "free",
            None,
            &waiting,
            None,
            Some(NotIncluded),
        ),
        (
            "free, off now",
            "free",
            None,
            &off_now,
            None,
            Some(NotIncluded),
        ),
        (
            "free, own off",
            "free",
            Some(false),
            &charging,
            None,
            Some(NotIncluded),
        ),
    ] {
        let catalog = rule(tier, own, None, link, switch);
        assert_eq!(catalog.reason, refusal, "{name}");
        assert_eq!(catalog.allowed, refusal.is_none(), "{name}");
        // A choice is kept through a pause: nobody loses a model to an outage.
        assert_eq!(
            catalog.included,
            matches!(refusal, None | Some(BillingAway)),
            "{name}"
        );
    }
    // 4: Free stays off while billing charges nobody, also where the tier's default is on.
    let mut generous = policy();
    generous["tiers"]["free"]["owner_limits"] = json!({});
    let free = crate::account_ladder::effective(&generous, "free").unwrap();
    let ids = crate::account_ladder::inherited(&generous, "free");
    for (link, allowed) in [
        (&never, true),
        (&foreign, true),
        (&off_now, false),
        (&waiting, false),
        (&charging, true),
    ] {
        let payer = PayerAccount {
            tier_id: "free",
            tiers: &ids,
            tier: Some(&free),
            own: None,
            paid_until: None,
        };
        let catalog = owner_catalog(payer, link, None, NOW, None);
        assert_eq!(catalog.allowed, allowed, "{link:?}");
    }
    // No account, no tier: nothing.
    assert!(!rule("", None, None, &never, None).included);
}

#[test]
fn only_a_charging_billing_makes_calls_billable_and_payers_charged() {
    let later = Some(NOW + 1);
    for (link, billable) in [
        (Link::default(), false),
        (link(false, State::Charging), false),
        (link(true, State::Waiting), false),
        (link(true, State::Charging), true),
        (link(true, State::CheckNeeded), true),
    ] {
        let plus = rule("plus", None, later, &link, None);
        assert_eq!(
            (plus.billable, plus.charged, plus.paying),
            (billable, billable, billable),
            "{link:?}"
        );
        let admin = rule(ADMINISTRATOR_TIER, None, later, &link, ON);
        assert_eq!(
            (admin.billable, admin.charged, admin.paying),
            (billable, false, false),
            "{link:?}"
        );
    }
    let charging = link(true, State::Charging);
    // Given Plus without a balance, an ended payment and a used up balance pay nothing.
    assert!(!rule("plus", None, None, &charging, None).paying);
    assert!(!rule("plus", None, Some(NOW), &charging, None).paying);
    assert!(!rule("free", None, None, &charging, off(CatalogReason::UsedUp)).paying);
    assert!(rule("free", None, None, &charging, ON).paying);
}

#[test]
fn the_pause_counts_from_the_earliest_sign_and_old_calls_from_the_floor() {
    let now = 10 * HOUR;
    let charging = link(true, State::Charging);
    assert!(!charging.paused(now, None));
    for since in [
        Link {
            lost_at: Some(now - HOUR),
            ..charging.clone()
        },
        Link {
            check_needed_at: Some(now - HOUR),
            lost_at: Some(now - 1),
            state: Some(State::CheckNeeded),
            ..charging.clone()
        },
    ] {
        assert!(since.paused(now, None), "{since:?}");
        assert!(!since.paused(now - 1, None), "{since:?}");
        // Neither before charging began nor switched off nor without ever having connected.
        for quiet in [
            Link {
                state: Some(State::Waiting),
                ..since.clone()
            },
            Link {
                switched_on: false,
                ..since.clone()
            },
            Link {
                first_connected_at: None,
                ..since.clone()
            },
        ] {
            assert!(!quiet.paused(now, None), "{quiet:?}");
        }
    }
    // The oldest unconfirmed call.
    assert!(charging.paused(now, Some(now - HOUR)));
    assert!(!charging.paused(now, Some(now - HOUR + 1)));
    let floored = Link {
        clock_floor: Some(now - 60),
        ..charging
    };
    assert_eq!(floored.clock_start(Some(1)), Some(now - 60));
    assert!(!floored.paused(now, Some(1)));
    assert_eq!(floored.clock_start(Some(now - 5)), Some(now - 5));
    assert_eq!(floored.clock_start(None), None);
}

#[test]
fn the_owner_pays_except_on_the_designer_and_offers_name_their_buyers() {
    assert_eq!(payer("agent", "owner", Some("visitor")), Some("owner"));
    assert_eq!(payer("agent", "owner", None), Some("owner"));
    assert_eq!(payer(DESIGNER, "admin", Some("person")), Some("person"));
    assert_eq!(payer(DESIGNER, "admin", None), None);
    assert_eq!(payer(DESIGNER, "admin", Some("")), None);
    for (offers, can_buy) in [
        (json!(null), false),
        (json!({"offers":[],"buyers":null}), false),
        (json!({"offers":[{"code":"plus"}],"buyers":null}), true),
        (
            json!({"offers":[{"code":"plus"}],"buyers":["me","you"]}),
            true,
        ),
        (json!({"offers":[{"code":"plus"}],"buyers":["you"]}), false),
        (json!({"offers":[{"code":"plus"}],"buyers":"me"}), false),
    ] {
        assert_eq!(
            offered(Some(&offers.to_string()), "me"),
            can_buy,
            "{offers}"
        );
    }
    assert!(!offered(None, "me") && !offered(Some("not json"), "me"));
}

fn sources(admin_tier: &str, admin_until: Option<u64>, paid: Option<(&str, u64)>) -> TierSources {
    TierSources {
        status: AccountStatus::Active,
        admin_tier: admin_tier.into(),
        admin_until,
        paid: paid.map(|(tier, until)| PaidSource {
            tier: tier.into(),
            until,
            reference: "r".into(),
        }),
        catalog_models: None,
    }
}

#[test]
fn a_tier_is_reported_from_the_grants_in_force() {
    let report = |sources: &TierSources, at| {
        let reported = reported(sources, &policy(), at).unwrap();
        (
            reported.tier,
            reported.source,
            reported.grant_until,
            reported.paid_until,
        )
    };
    let free = ("free".to_owned(), "none", None, None);
    assert_eq!(report(&sources("free", None, None), 5), free);
    // Never named by an administrator and unknown to the ladder: nothing above Free.
    assert_eq!(report(&sources("anonymous", None, None), 5), free);
    let both = sources("plus", Some(10), Some(("max", 20)));
    assert_eq!(
        report(&both, 9),
        ("max".to_owned(), "both", Some(10), Some(20))
    );
    assert_eq!(
        report(&both, 10),
        ("max".to_owned(), "paid", None, Some(20))
    );
    assert_eq!(report(&both, 20), free);
    assert_eq!(
        report(&sources("plus", None, None), 5),
        ("plus".to_owned(), "grant", None, None)
    );
    assert_eq!(
        report(&sources("administrator", None, None), 5),
        ("administrator".to_owned(), "grant", None, None)
    );
}

/// The store with [`policy`] and `alice` on `tier`.
async fn store(tier: &str) -> Fixture {
    let f = Fixture::new().await;
    f.repo().write_access_policy(&policy()).unwrap();
    // The fixture's guest is on Free; a real one is on the visitors' tier, which makes it a guest.
    let mut guest = f.repo().account_by_id("guest_test").await.unwrap().unwrap();
    guest["tier_id"] = json!(crate::ANONYMOUS_TIER);
    sqlx::query("UPDATE user_accounts SET value=? WHERE user_id='guest_test'")
        .bind(f.codec.seal(&guest).unwrap())
        .execute(&f.accounts)
        .await
        .unwrap();
    if tier != FREE_TIER {
        f.repo()
            .update_account_access("alice", 1, AccountStatus::Active, tier)
            .await
            .unwrap();
    }
    f
}

/// Sets `billing_link` columns, as the connection will.
async fn set_link(f: &Fixture, set: &str) {
    let changed = sqlx::query(&format!("UPDATE billing_link SET {set} WHERE id=1"))
        .execute(&f.app)
        .await
        .unwrap();
    assert_eq!(changed.rows_affected(), 1);
}

async fn set_switch(f: &Fixture, user: &str, allowed: bool, reason: &str) {
    sqlx::query("INSERT OR REPLACE INTO billing_catalog_access VALUES(?,?,?,1)")
        .bind(user)
        .bind(allowed)
        .bind(reason)
        .execute(&f.app)
        .await
        .unwrap();
}

/// An agent of `owner` in the fixture's one agent database.
async fn agent(f: &Fixture, id: &str, owner: &str) {
    sqlx::query("INSERT INTO agent_directory VALUES(?,?)")
        .bind(id)
        .bind(owner)
        .execute(&f.app)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO agents(id,status,metadata,revision,updated_at) VALUES(?,'active',?,1,0)",
    )
    .bind(id)
    .bind(f.repo().seal(&json!({"owner_id":owner})).unwrap())
    .execute(&f.agent)
    .await
    .unwrap();
}

async fn access(f: &Fixture, user: &str, agent: &str) -> crate::authority::LiveAccess {
    let repo: Repository<'_, Codec> = Repository::new(
        f.root.path(),
        &f.app,
        &f.accounts,
        &f.agent,
        agent,
        user,
        &f.codec,
    );
    repo.live_access(user, agent).await.unwrap()
}

const CHARGING: &str = "switched_on=1,first_connected_at=1,state='charging'";

#[tokio::test]
async fn without_billing_every_owner_keeps_the_answer_the_plan_gave() {
    for (tier, default) in [("free", false), ("plus", true), ("administrator", true)] {
        let f = store(tier).await;
        agent(&f, "hers", "alice").await;
        for own in [None, Some(true), Some(false), None] {
            // Administrators are not limited, so the setting is refused for them.
            let saved = f.repo().set_catalog_models("alice", own).await;
            assert_eq!(saved.is_ok(), tier != "administrator");
            let expected = if tier == "administrator" {
                true
            } else {
                own.unwrap_or(default)
            };
            for path in ["switched_on=0", "switched_on=1,lost_at=1"] {
                set_link(&f, path).await;
                // A switch left over from somewhere decides nothing without a connection.
                set_switch(&f, "alice", !expected, "used_up").await;
                for user in ["alice", "admin"] {
                    let live = access(&f, user, "hers").await;
                    let label = format!("{tier} {own:?} {path} {user}");
                    assert_eq!(live.payer_id, "alice", "{label}");
                    assert_eq!(live.owner_catalog.allowed, expected, "{label}");
                    assert_eq!(live.owner_catalog.included, expected, "{label}");
                    assert_eq!(
                        live.owner_catalog.reason,
                        (!expected).then_some(CatalogReason::NotIncluded),
                        "{label}"
                    );
                    assert!(
                        !live.owner_catalog.billable
                            && !live.owner_catalog.charged
                            && !live.owner_catalog.paying,
                        "{label}"
                    );
                    assert!(!live.own_models_closed(), "{label}");
                    assert_eq!(
                        live.owner_catalog,
                        f.repo().owner_catalog("alice").await.unwrap(),
                        "{label}"
                    );
                }
            }
        }
    }
}

#[tokio::test]
async fn an_outage_gives_each_owner_the_reason_that_is_true_for_them() {
    let f = store("plus").await;
    agent(&f, "hers", "alice").await;
    set_link(&f, &format!("{CHARGING},lost_at=1")).await;
    let reason = || async {
        let live = access(&f, "admin", "hers").await;
        assert_eq!(
            live.owner_catalog,
            f.repo().owner_catalog("alice").await.unwrap()
        );
        // A person's own model and the agent's rights go on.
        assert!(live.owner_tier_allows_model("mine", "alice"));
        assert!(!live.own_models_closed());
        assert_eq!(
            live.owner_tier_allows_model("cloud", "admin"),
            live.owner_catalog.included
        );
        live.owner_catalog.reason
    };
    assert_eq!(reason().await, Some(CatalogReason::BillingAway));
    set_switch(&f, "alice", false, "used_up").await;
    assert_eq!(reason().await, Some(CatalogReason::UsedUp));
    set_switch(&f, "alice", false, "no_balance").await;
    assert_eq!(reason().await, Some(CatalogReason::NoBalance));
    set_switch(&f, "alice", true, "none").await;
    assert_eq!(reason().await, Some(CatalogReason::BillingAway));
    f.repo()
        .set_catalog_models("alice", Some(false))
        .await
        .unwrap();
    assert_eq!(reason().await, Some(CatalogReason::NotIncluded));
    // An administrator's agents go on.
    assert!(
        access(&f, "alice", "shared_default")
            .await
            .owner_catalog
            .allowed
    );
    // Reached again: the switch decides alone.
    set_link(&f, "lost_at=NULL").await;
    f.repo().set_catalog_models("alice", None).await.unwrap();
    assert_eq!(reason().await, None);
    // What cannot be read is never taken for "allowed".
    set_link(&f, "state='someday'").await;
    let repo = f.repo();
    assert!(repo.live_access("alice", "shared_default").await.is_err());
    set_link(&f, "state='charging'").await;
    set_switch(&f, "admin", false, "someday").await;
    assert!(repo.live_access("alice", "shared_default").await.is_err());
    sqlx::query("DELETE FROM billing_link")
        .execute(&f.app)
        .await
        .unwrap();
    assert!(repo.live_access("alice", "shared_default").await.is_err());
    assert!(repo.owner_catalog("alice").await.is_err());
}

#[tokio::test]
async fn on_the_designer_the_person_pays_and_its_owner_never_does() {
    let f = store("free").await;
    agent(&f, DESIGNER, "admin").await;
    agent(&f, "ordinary", "admin").await;
    // Without billing: the person's own plan decides, and own models stay open.
    let live = access(&f, "alice", DESIGNER).await;
    assert_eq!(live.payer_id, "alice");
    assert_eq!(live.agent_owner_id, "admin");
    assert_eq!(live.owner_catalog.reason, Some(CatalogReason::NotIncluded));
    assert!(!live.own_models_closed());

    set_link(&f, CHARGING).await;
    // Free without credit, then with it, then Plus: her switch, not the owner's.
    let live = access(&f, "alice", DESIGNER).await;
    assert!(!live.owner_catalog.allowed && live.own_models_closed());
    assert_eq!(live.owner_catalog.reason, Some(CatalogReason::NoBalance));
    set_switch(&f, "admin", false, "used_up").await;
    set_switch(&f, "alice", true, "none").await;
    let live = access(&f, "alice", DESIGNER).await;
    assert!(live.owner_catalog.allowed && live.owner_catalog.charged && live.owner_catalog.paying);
    assert!(live.own_models_closed());
    f.repo()
        .update_account_access("alice", 1, AccountStatus::Active, "plus")
        .await
        .unwrap();
    set_switch(&f, "alice", false, "used_up").await;
    let live = access(&f, "alice", DESIGNER).await;
    assert_eq!(live.owner_catalog.reason, Some(CatalogReason::UsedUp));
    // A guest is nobody who can pay, and the owner does not pay instead.
    let live = access(&f, "guest_test", DESIGNER).await;
    assert_eq!(live.payer_id, "");
    assert!(!live.owner_catalog.included && !live.owner_catalog.charged);
    assert_eq!(live.owner_catalog.reason, Some(CatalogReason::NotIncluded));
    assert!(live.own_models_closed());
    // An administrator is never charged, there or on their other agents, whoever writes.
    let live = access(&f, "admin", DESIGNER).await;
    assert!(live.owner_catalog.allowed && !live.owner_catalog.charged);
    assert!(!live.own_models_closed());
    for user in ["alice", "guest_test"] {
        let live = access(&f, user, "ordinary").await;
        assert_eq!(live.payer_id, "admin", "{user}");
        assert!(live.owner_catalog.allowed && !live.owner_catalog.charged);
        assert!(!live.own_models_closed(), "{user}");
    }
    // On a member's ordinary agent the owner pays for their visitor too.
    agent(&f, "hers", "alice").await;
    let live = access(&f, "guest_test", "hers").await;
    assert_eq!(live.payer_id, "alice");
    assert_eq!(live.owner_catalog.reason, Some(CatalogReason::UsedUp));
}

type Change = (i64, String, String, String, Option<i64>, Option<i64>, i64);

async fn changes(f: &Fixture) -> Vec<Change> {
    sqlx::query_as(
        "SELECT change,user_id,tier,source,grant_until,paid_until,since FROM tier_changes ORDER BY change",
    )
    .fetch_all(&f.accounts)
    .await
    .unwrap()
}

/// Paid Plus until `until`, named `reference`.
fn plus(until: u64, reference: &str) -> PaidSource {
    PaidSource {
        tier: "plus".into(),
        until,
        reference: reference.into(),
    }
}

async fn newest_change(f: &Fixture) -> i64 {
    webagent_accounts::newest_tier_change(&f.accounts)
        .await
        .unwrap()
}

async fn written(f: &Fixture) -> (i64, i64, Value) {
    let audits = sqlx::query_scalar("SELECT count(*) FROM events")
        .fetch_one(&f.app)
        .await
        .unwrap();
    let account = f.repo().account_by_id("alice").await.unwrap().unwrap();
    (audits, newest_change(f).await, account)
}

#[tokio::test]
async fn ended_grants_are_changes_of_their_own_with_their_own_ends_and_only_once() {
    let f = store("free").await;
    webagent_accounts::keep_tier_changes(&f.accounts, 0)
        .await
        .unwrap();
    let start = unix_now();
    let (first, second) = (start + 1_000, start + 2_000);
    let repo = f.repo();
    repo.update_account_tier("alice", 1, AccountStatus::Active, "max", Some(first))
        .await
        .unwrap();
    repo.apply_paid_grant("alice", &plus(second, "g1"), unix_now())
        .await
        .unwrap();
    // The API was down while both ended; nothing else is written for them later.
    let late = second + 5_000;
    assert!(repo
        .end_passed_grants("alice", late)
        .await
        .unwrap()
        .is_some());
    assert!(repo
        .end_passed_grants("alice", late)
        .await
        .unwrap()
        .is_none());
    let rows = changes(&f).await;
    let time = |at: u64| i64::try_from(at).unwrap();
    let seen: Vec<_> = rows
        .iter()
        .map(|row| (row.0, row.2.as_str(), row.3.as_str(), row.4, row.5))
        .collect();
    assert_eq!(
        seen,
        [
            (1, "max", "grant", Some(time(first)), None),
            (2, "max", "both", Some(time(first)), Some(time(second))),
            (3, "plus", "paid", None, Some(time(second))),
            (4, "free", "none", None, None),
        ]
    );
    assert_eq!((rows[2].6, rows[3].6), (time(first), time(second)));
    assert!(rows[0].6 >= time(start) && rows[1].6 >= rows[0].6);
    assert!(repo.accounts_above_free().await.unwrap().is_empty());
}

#[tokio::test]
async fn a_change_over_an_ended_grant_notes_the_end_first() {
    let f = store("free").await;
    webagent_accounts::keep_tier_changes(&f.accounts, 0)
        .await
        .unwrap();
    let repo = f.repo();
    let end = unix_now() + 1_000;
    repo.apply_paid_grant("alice", &plus(end, "g1"), unix_now())
        .await
        .unwrap();
    let revision = || async {
        repo.account_by_id("alice").await.unwrap().unwrap()["access_revision"]
            .as_u64()
            .unwrap()
    };
    // The grant's end passes unnoticed; then an administrator gives Max.
    let passed = end - 2_000;
    let account = repo.account_by_id("alice").await.unwrap().unwrap();
    let mut stale = account.clone();
    stale["paid"]["until"] = json!(passed);
    sqlx::query("UPDATE user_accounts SET value=? WHERE user_id='alice'")
        .bind(repo.seal(&stale).unwrap())
        .execute(&f.accounts)
        .await
        .unwrap();
    repo.update_account_access("alice", revision().await, AccountStatus::Active, "max")
        .await
        .unwrap();
    let rows = changes(&f).await;
    assert_eq!(rows.len(), 3);
    assert_eq!(
        (rows[1].2.as_str(), rows[1].3.as_str(), rows[1].6),
        ("free", "none", i64::try_from(passed).unwrap())
    );
    assert_eq!((rows[2].2.as_str(), rows[2].3.as_str()), ("max", "grant"));
    assert!(rows[2].6 > rows[1].6);
    let row = repo.accounts_above_free().await.unwrap().remove(0);
    assert_eq!((row.tier_id.as_str(), row.paid_tier), ("max", None));
    assert_eq!(row.since, u64::try_from(rows[2].6).ok());
    // An ended grant that is named by its reference is ended, not an error.
    repo.apply_paid_grant("alice", &plus(end, "g2"), unix_now())
        .await
        .unwrap();
    for (reference, result, left) in [
        ("g1", PaidResult::Unchanged, Some("g2")),
        ("g2", PaidResult::Applied, None),
        ("g2", PaidResult::Unchanged, None),
    ] {
        let ended = repo
            .end_paid_grant("alice", reference, unix_now())
            .await
            .unwrap();
        assert_eq!((ended.result, ended.tier.as_str()), (result, "max"));
        assert_eq!(
            ended.paid.as_ref().map(|paid| paid.reference.as_str()),
            left
        );
    }
}

#[tokio::test]
async fn an_unchanged_write_leaves_no_trace_and_the_catalog_setting_is_no_tier_change() {
    let f = store("free").await;
    let repo = f.repo();
    let end = unix_now() + 1_000;
    repo.apply_paid_grant("alice", &plus(end, "g1"), unix_now())
        .await
        .unwrap();
    // Never connected: the number rises, no row is kept.
    assert_eq!(newest_change(&f).await, 1);
    assert!(changes(&f).await.is_empty());
    let before = written(&f).await;
    repo.apply_paid_grant("alice", &plus(end, "g1"), unix_now())
        .await
        .unwrap();
    repo.set_catalog_models("alice", None).await.unwrap();
    assert_eq!(written(&f).await, before);
    // Off and on again are both stored, and billing hears of neither.
    for allowed in [Some(false), Some(true)] {
        let (_, sources) = repo.set_catalog_models("alice", allowed).await.unwrap();
        assert_eq!(sources.catalog_models, allowed);
        let account = repo.account_by_id("alice").await.unwrap().unwrap();
        assert_eq!(account["catalog_models"], json!(allowed));
    }
    assert_eq!(newest_change(&f).await, 1);
    // The same tier under another reference is stored, but nothing billing hears changed.
    repo.apply_paid_grant("alice", &plus(end, "g2"), unix_now())
        .await
        .unwrap();
    assert_eq!(newest_change(&f).await, 1);
    // The row keeps the time of its last real change.
    let row = repo.accounts_above_free().await.unwrap().remove(0);
    assert!(row.since.is_some_and(|since| since < end));
}

#[tokio::test]
async fn the_tier_index_is_brought_in_line_or_left_alone() {
    let f = store("free").await;
    let repo = f.repo();
    let end = unix_now() + 1_000;
    repo.apply_paid_grant("alice", &plus(end, "g1"), unix_now())
        .await
        .unwrap();
    let right = repo.accounts_above_free().await.unwrap();
    // The administrator made at installation is added; a correct row keeps its time.
    repo.reconcile_account_tiers().await.unwrap();
    let rows = repo.accounts_above_free().await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (
            rows[0].user_id.as_str(),
            rows[0].tier_id.as_str(),
            rows[0].since
        ),
        ("admin", "administrator", None)
    );
    assert_eq!(rows[1..], right[..]);
    // A wrong row, and rows of an account that is gone and of one on Free.
    sqlx::raw_sql(
        "UPDATE account_tiers SET paid_tier=NULL WHERE user_id='alice';
        INSERT INTO account_tiers(user_id,tier_id,admin_tier) VALUES('gone','plus','plus'),('guest_test','plus','plus');",
    )
    .execute(&f.accounts)
    .await
    .unwrap();
    repo.reconcile_account_tiers().await.unwrap();
    let rows = repo.accounts_above_free().await.unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].paid_tier.as_deref(), Some("plus"));
    assert_eq!(rows[1].since, None);
    // Empty: filled again. No change is noted by any of it.
    sqlx::query("DELETE FROM account_tiers")
        .execute(&f.accounts)
        .await
        .unwrap();
    repo.reconcile_account_tiers().await.unwrap();
    assert_eq!(repo.accounts_above_free().await.unwrap(), rows);
    assert_eq!(newest_change(&f).await, 1);
    // One record that cannot be read: an error, and nothing changed.
    sqlx::raw_sql(
        "DELETE FROM account_tiers WHERE user_id='admin';
        UPDATE user_accounts SET value=x'00' WHERE user_id='guest_test';",
    )
    .execute(&f.accounts)
    .await
    .unwrap();
    assert!(repo.reconcile_account_tiers().await.is_err());
    assert_eq!(repo.accounts_above_free().await.unwrap(), rows[1..]);
}

#[tokio::test]
async fn starting_again_keeps_what_billing_left() {
    let f = store("free").await;
    set_link(&f, "newest_change=7,first_connected_at=3").await;
    schema(&f.app, &f.accounts).await.unwrap();
    assert_eq!(newest_change(&f).await, 7);
    assert!(!f.repo().can_buy("alice").await.unwrap());
    let offers = json!({"test_mode":true,"offers":[{"code":"plus"}],"buyers":["alice"]});
    sqlx::query("UPDATE billing_link SET offers=?")
        .bind(offers.to_string())
        .execute(&f.app)
        .await
        .unwrap();
    assert!(f.repo().can_buy("alice").await.unwrap());
    assert!(!f.repo().can_buy("admin").await.unwrap());
}

#[tokio::test]
async fn nobody_buys_while_billing_paused_their_buying() {
    use crate::billing_store::set_purchases_blocked;
    let f = store("free").await;
    sqlx::query("UPDATE billing_link SET offers=?")
        .bind(json!({"offers":[{"code":"plus"}]}).to_string())
        .execute(&f.app)
        .await
        .unwrap();
    for blocked in [true, true, false, false] {
        set_purchases_blocked(&f.app, "alice", blocked)
            .await
            .unwrap();
        assert_eq!(f.repo().can_buy("alice").await.unwrap(), !blocked);
        assert!(f.repo().can_buy("admin").await.unwrap());
    }
}

/// Bridge models close with the start of charging and stay closed; one marked for administrators
/// only is closed at any time. Neither ever is to an administrator who pays.
#[test]
fn some_models_are_for_administrators_only() {
    let since = |link: Link| Link {
        charging_since: Some(5),
        ..link
    };
    for (link, bridges_closed) in [
        (Link::default(), false),
        (link(true, State::Waiting), false),
        (link(true, State::Charging), true),
        (link(true, State::CheckNeeded), true),
        (since(link(false, State::Charging)), true),
        (since(link(true, State::Waiting)), true),
    ] {
        let owner = rule("plus", None, None, &link, ON);
        assert_eq!(owner.closes(false, true), bridges_closed, "{link:?}");
        assert!(owner.closes(true, false) && !owner.closes(false, false));
        assert!(OwnerCatalog::nobody(&link).closes(true, false));
        let administrator = rule("administrator", None, None, &link, None);
        assert!(!administrator.closes(true, true));
    }
}

#[tokio::test]
async fn a_kept_look_never_gives_old_facts_about_bridges_or_administrators() {
    use crate::account_looks::is_kept;
    use crate::authority::between_reads::{Change, Read, CHANGES};
    let f = store("free").await;
    agent(&f, "hers", "alice").await;
    let free = f.repo().account_by_id("alice").await.unwrap().unwrap();
    f.repo()
        .update_account_access("alice", 1, AccountStatus::Active, ADMINISTRATOR_TIER)
        .await
        .unwrap();
    let administrator = f.repo().account_by_id("alice").await.unwrap().unwrap();
    // Saves the payer's account and whether billing is on, as another process would.
    let save = |account: &Value, billing: bool| -> Change {
        let (accounts, app) = (f.accounts.clone(), f.app.clone());
        let sealed = f.codec.seal(account).unwrap();
        Box::pin(async move {
            sqlx::query("UPDATE billing_link SET switched_on=? WHERE id=1")
                .bind(billing)
                .execute(&app)
                .await
                .unwrap();
            sqlx::query("UPDATE user_accounts SET value=? WHERE user_id='alice'")
                .bind(sealed)
                .execute(&accounts)
                .await
                .unwrap();
        })
    };
    let charge = || -> Change {
        let app = f.app.clone();
        Box::pin(async move {
            sqlx::query("UPDATE billing_link SET switched_on=1 WHERE id=1")
                .execute(&app)
                .await
                .unwrap();
        })
    };
    // Whether the payer is an administrator, and whether bridge models are closed.
    let facts = || async {
        let catalog = access(&f, "admin", "hers").await.owner_catalog;
        // The next check starts from this one's last look.
        assert!(is_kept(&f.accounts, "admin", Some("alice")));
        (catalog.administrator, catalog.bridges_closed)
    };
    let during = |read: Read, change: Change| {
        let changes = std::cell::RefCell::new(vec![(read, change)]);
        CHANGES.scope(changes, async {
            let facts = facts().await;
            CHANGES.with(|left| assert!(left.borrow().is_empty(), "the change was not made"));
            facts
        })
    };
    set_link(&f, CHARGING).await;
    set_link(&f, "switched_on=0").await;
    assert_eq!(facts().await, (true, false));

    // Both between two checks.
    save(&free, true).await;
    assert_eq!(facts().await, (false, true));

    // No administrator any more after the first look: a second round.
    save(&administrator, false).await;
    assert_eq!(facts().await, (true, false));
    let change = save(&free, false);
    assert_eq!(during(Read::Agent, change).await, (false, false));

    // Charging starts just after billing was read: true at that read, and the next check knows.
    save(&administrator, false).await;
    assert_eq!(facts().await, (true, false));
    assert_eq!(during(Read::Application, charge()).await, (true, false));
    assert_eq!(facts().await, (true, true));

    // Both just after billing was read: the second round reads both again.
    save(&administrator, false).await;
    assert_eq!(facts().await, (true, false));
    let change = save(&free, true);
    assert_eq!(during(Read::Application, change).await, (false, true));
}
