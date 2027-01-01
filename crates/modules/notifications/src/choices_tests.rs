// The workspace has no clippy.toml with `allow-unwrap-in-tests` yet.
#![allow(clippy::unwrap_used)]

use super::*;

fn parsed(value: Value) -> Choices {
    Choices::parse(&value).unwrap()
}

#[test]
fn everything_starts_as_shipped_and_a_new_agent_is_on() {
    let none = Choices::default();
    assert!(none.on("new-agent"));
    assert!(none.page(NEEDS, Some("new-agent")) && none.phone(NEEDS, Some("new-agent")));
    assert!(none.page(RESUMED, Some("a")) && !none.phone(RESUMED, Some("a")));
    assert!(none.page("security", None) && !none.phone("security", None));
}

#[test]
fn an_agent_differs_from_the_general_choice_and_off_ends_everything() {
    let choices = parsed(json!({
        "types": {"finished": {"phone": false}, "billing": {"page": false}},
        "agents": {"a": {"types": {"finished": {"phone": true}}}, "b": {"on": false},
            "c": {"on": true}},
    }));
    assert!(choices.phone(FINISHED, Some("a")));
    assert!(!choices.phone(FINISHED, Some("c")) && choices.page(FINISHED, Some("c")));
    assert!(
        !choices.on("b") && !choices.page(NEEDS, Some("b")) && !choices.phone(NEEDS, Some("b"))
    );
    assert!(!choices.shows_notice("billing_credit_low") && choices.shows_notice("storage_level"));
    assert!(choices.shows_notice("account_security") && choices.shows_notice("something_new"));
    let mut page = json!({"unread": 2, "notices": [
        {"id": 2, "kind": "billing_credit_low", "read_at": null},
        {"id": 1, "kind": "storage_level", "read_at": null}]});
    choices.keep_notices(&mut page);
    assert_eq!(
        (&page["unread"], &page["notices"][0]["id"]),
        (&json!(1), &json!(1))
    );
    // What says nothing is not stored.
    assert!(choices.view()["agents"].get("c").is_none());
    assert_eq!(parsed(choices.view()), choices);
}

#[test]
fn what_cannot_be_set_is_refused() {
    for (types, agents) in [
        (json!({"loud": {"page": true}}), json!({})),
        (json!({"security": {"page": false}}), json!({})),
        (json!({"storage": {"phone": true}}), json!({})),
        (json!({"needs": {"page": 1}}), json!({})),
        (json!({"needs": {"sms": true}}), json!({})),
        (
            json!({}),
            json!({"a": {"types": {"billing": {"page": false}}}}),
        ),
        (json!({}), json!({"a b": {"on": false}})),
        (json!({}), json!({"a": {"on": "no"}})),
        (json!({}), json!({"a": {"mute": true}})),
        (json!([]), json!({})),
    ] {
        let given = json!({"types": types, "agents": agents});
        assert!(Choices::parse(&given).is_err(), "{given}");
    }
    assert!(Choices::parse(&json!({})).is_err());
}

#[tokio::test]
async fn a_save_over_an_older_revision_changes_nothing() {
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    schema(&pool).await.unwrap();
    assert_eq!(read(&pool, "p").await.unwrap(), (Choices::default(), 0));
    let off = parsed(json!({"types": {}, "agents": {"a": {"on": false}}}));
    assert_eq!(write(&pool, "p", &off, 3).await.unwrap(), None);
    assert_eq!(write(&pool, "p", &off, 0).await.unwrap(), Some(1));
    assert_eq!(
        write(&pool, "p", &Choices::default(), 0).await.unwrap(),
        None
    );
    assert_eq!(read(&pool, "p").await.unwrap(), (off.clone(), 1));
    assert_eq!(
        write(&pool, "p", &Choices::default(), 1).await.unwrap(),
        Some(2)
    );
    assert_eq!(read(&pool, "q").await.unwrap().1, 0);
    forget_person(&mut pool.acquire().await.unwrap(), "p")
        .await
        .unwrap();
    assert_eq!(read(&pool, "p").await.unwrap(), (Choices::default(), 0));
}

#[test]
fn a_pop_up_follows_the_page_and_sounds_and_times_are_checked() {
    let none = Choices::default();
    assert!(none.popup(NEEDS, Some("a")) && !none.popup(RESUMED, Some("a")));
    let choices = parsed(json!({
        "types": {"finished": {"page": false}, "needs": {"sound": "bell"}},
        "agents": {"a": {"sound": "knock", "types": {"failed": {"popup": false, "sound": "none"}}}},
        "stay": {"answer": 30, "rest": 0}, "sound": "drop",
    }));
    // The page does not keep it, so nothing can pop up.
    assert!(!choices.popup(FINISHED, None));
    assert!(!choices.popup(FAILED, Some("a")) && choices.popup(FAILED, Some("b")));
    assert_eq!(parsed(choices.view()), choices);
    for (stay, sound) in [
        (json!({"rest": 2}), json!("bell")),
        (json!({"rest": 601}), json!("bell")),
        (json!({"rest": "8"}), json!("bell")),
        (json!({"all": 8}), json!("bell")),
        (json!([8]), json!("bell")),
        (json!({}), json!("siren")),
        (json!({}), json!(1)),
    ] {
        let value = json!({"types": {}, "agents": {}, "stay": stay, "sound": sound});
        assert!(Choices::parse(&value).is_err(), "{value}");
    }
    for value in [
        json!({"types": {"needs": {"sound": "siren"}}, "agents": {}}),
        json!({"types": {}, "agents": {"a": {"sound": "siren"}}}),
    ] {
        assert!(Choices::parse(&value).is_err(), "{value}");
    }
    let shipped = defaults_view();
    let stay = shipped["stay"].clone();
    assert!(parse_stay(&stay).is_ok() && sound(&shipped["sound"]).is_ok());
}
