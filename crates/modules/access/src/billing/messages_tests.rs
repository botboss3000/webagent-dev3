//! The sentences and the field checks of billing's messages, against the contract's examples
//! file, which both programs replay (`src/access_moved_tests/billing/examples_tests.rs`).
use super::*;
use sha2::{Digest, Sha256};

const EXAMPLES: &str = include_str!("../../tests/billing-protocol-examples.json");

fn examples() -> Value {
    serde_json::from_str(EXAMPLES).unwrap()
}

fn body(fields: Value) -> Body {
    fields.as_object().unwrap().clone()
}

fn wrong(kind: &str, fields: Value) -> (&'static str, Option<&'static str>) {
    let refusal = read(kind, &body(fields)).unwrap_err();
    (refusal.code, refusal.field)
}

/// The billing program holds the same file, and compares it with the contract's.
#[test]
fn the_examples_are_the_contracts() {
    let digest: String = Sha256::digest(EXAMPLES)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(
        digest,
        "c82725dc7d6aed14e263b35b317a67a82a154ea55ae8e399278b25328ef6f4cb"
    );
}

#[test]
fn every_notice_and_alert_has_the_contracts_sentence() {
    let examples = examples();
    type Known = fn(&str) -> Option<(&'static str, &'static str)>;
    for (list, count, known) in [
        ("notice_kinds", 13, notice as Known),
        ("admin_alert_kinds", 17, alert as Known),
    ] {
        let kinds = examples[list].as_object().unwrap();
        assert_eq!(kinds.len(), count);
        for (kind, expected) in kinds {
            let (severity, text) = known(kind).unwrap_or_else(|| panic!("{kind}"));
            assert_eq!(expected["severity"], severity, "{kind}");
            assert_eq!(expected["text"], text, "{kind}");
        }
        assert_eq!(known("something_else"), None);
    }
}

/// Somebody whose last payment failed is told how to continue, and not that they have Plus.
#[test]
fn an_unpaid_plan_leads_to_the_open_bill() {
    assert_eq!(
        link_refused("plan_unpaid"),
        Some("Your last Plus payment failed. Open Billing details and pay the open bill to continue Plus.")
    );
}

#[test]
fn details_follow_the_sentence_and_stay_inside_the_alert_table() {
    let none =
        json!({"user":null,"entry_id":null,"model":null,"held_id":null,"count":null,"code":null});
    assert_eq!(with_details("Text.", &none), "Text.");
    let mut some = none.clone();
    some["entry_id"] = json!("example_large");
    some["count"] = json!(3);
    assert_eq!(
        with_details("Text.", &some),
        "Text. (entry example_large, count 3)"
    );
    some["model"] = json!("m".repeat(600));
    assert_eq!(with_details("Text.", &some).chars().count(), 512);
}

#[test]
fn fields_are_checked_one_by_one() {
    // The start has no call, and every other position has one.
    for (after, call) in [(json!(0), json!("c_1")), (json!(5), Value::Null)] {
        assert_eq!(
            wrong("read_usage", json!({"after":after,"after_call_id":call})),
            ("bad_request", Some("after_call_id"))
        );
    }
    // A reason belongs to its answer.
    for (allowed, reason) in [(true, "used_up"), (false, "none")] {
        assert_eq!(
            wrong(
                "set_catalog_access",
                json!({"user":"u_1","allowed":allowed,"reason":reason})
            ),
            ("bad_request", Some("reason"))
        );
    }
    assert_eq!(
        wrong(
            "end_grant",
            json!({"user":"Not An Id","grant_reference":"g"})
        ),
        ("bad_request", Some("user"))
    );
    assert_eq!(wrong("payment_link", json!({})), ("unknown_type", None));
    // What keeping chats ready cost is a whole number of cents that is always sent.
    let mut summary = json!({"user":"u_1","as_of":9,"source":"none","allowance_cents":0,
        "allowance_used_cents":0,"credit_cents":0,"owed_cents":0,"period_ends":null,
        "renewal":"none","renewal_at":null,"purchases_blocked":false});
    let field = ("bad_request", Some("ready_cents"));
    assert_eq!(wrong("set_plan_summary", summary.clone()), field);
    for bad in [json!(-1), json!(1.5), json!("12"), Value::Null] {
        summary["ready_cents"] = bad;
        assert_eq!(wrong("set_plan_summary", summary.clone()), field);
    }
    for good in [0, 12] {
        summary["ready_cents"] = json!(good);
        let Message::PlanSummary { summary: kept, .. } =
            read("set_plan_summary", &body(summary.clone())).unwrap()
        else {
            panic!("another message");
        };
        assert_eq!(kept["ready_cents"], good);
    }
}

#[test]
fn offers_are_few_and_different_and_name_buyers_in_test_mode() {
    let offer = |code: &str| json!({"code":code,"kind":"credit","label":"$5","renews":false});
    let offers = |offers: Vec<Value>| json!({"test_mode":false,"offers":offers,"buyers":null});
    let many: Vec<Value> = (0..9).map(|n| offer(&format!("c{n}"))).collect();
    assert!(read("offers", &body(offers(many[..8].to_vec()))).is_ok());
    for bad in [many, vec![offer("c1"), offer("c1")], vec![offer("C 1")]] {
        assert_eq!(
            wrong("offers", offers(bad)),
            ("bad_request", Some("offers"))
        );
    }
    let buyers: Vec<String> = (0..201).map(|n| format!("u_{n}")).collect();
    for buyers in [json!(buyers), json!(["Not An Id"])] {
        let mut wanted = offers(Vec::new());
        wanted["buyers"] = buyers;
        assert_eq!(wrong("offers", wanted), ("bad_request", Some("buyers")));
    }
    // What is stored holds the contract's fields only.
    let mut extra = offers(vec![offer("c1")]);
    extra["more"] = json!("x");
    assert_eq!(
        read("offers", &body(extra)).unwrap(),
        Message::Offers(offers(vec![offer("c1")]))
    );
}

#[test]
fn an_answer_says_what_billing_does_or_counts_as_none() {
    let answer = |ok: bool, fields: Value| Answer {
        ok,
        body: body(fields),
    };
    let greeting = json!({"state":"check_needed","check_reason":"billing_restored",
        "charging_since":7,"prices_revision":5});
    assert_eq!(
        heard("hello", &answer(true, greeting.clone())).unwrap(),
        Heard {
            state: Some((State::CheckNeeded, Some("billing_restored".into()))),
            charging_since: Some(Some(7)),
            prices_revision: Some(5),
        }
    );
    let mut unknown = greeting;
    unknown["state"] = json!("someday");
    assert!(heard("service_status", &answer(true, unknown)).is_err());
    let conflict = json!({"error":"revision_conflict","revision":6});
    let heard_six = heard("set_prices", &answer(false, conflict)).unwrap();
    assert_eq!(heard_six.prices_revision, Some(6));
    let refused = answer(false, json!({"error":"unavailable"}));
    assert_eq!(heard("hello", &refused).unwrap(), Heard::default());
    assert_eq!(
        heard("usage_ready", &answer(true, json!({}))).unwrap(),
        Heard::default()
    );
}
