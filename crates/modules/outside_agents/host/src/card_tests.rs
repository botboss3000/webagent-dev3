//! What the agent's pages are told about outside agents.
use crate::consent_tests::Desk;
use crate::tests::{AGENT, T0};
use serde_json::{json, Value};
use webagent_access::outside_access::OutsideAccess;
use webagent_access_host_storage::AccessRepositoryStore;

fn registration(desk: &Desk, mode: &str) {
    let store = &desk.fixture.store;
    let mut policy = store.read_access_policy().unwrap();
    policy["registration"] = json!(mode);
    store.write_access_policy(&policy).unwrap();
}

#[tokio::test]
async fn the_card_tells_the_app_switch_the_addresses_and_whether_visitors_come_in() {
    let desk = Desk::new().await;
    registration(&desk, "open");
    let card = desk.at(T0).card(AGENT).await.unwrap().unwrap();
    assert_eq!(
        card,
        json!({"enabled":true,"visitors":true,"short_name":"helper",
            "addresses":{"common":"https://app.example/mcp",
                "mcp":"https://app.example/agent/helper/mcp",
                "a2a":"https://app.example/agent/helper/a2a"}})
    );
    registration(&desk, "restricted");
    desk.fixture.app_switch(false, 20);
    let mut door = desk.at(T0);
    door.origin = None;
    let card = door.card(AGENT).await.unwrap().unwrap();
    assert_eq!(
        card,
        json!({"enabled":false,"visitors":false,"short_name":"helper",
            "addresses":null})
    );
}

#[tokio::test]
async fn a_person_is_given_the_addresses_of_the_open_ways_only() {
    let desk = Desk::new().await;
    let given = async |level: &OutsideAccess| -> Option<Value> {
        desk.at(T0).open_addresses(AGENT, level).await.unwrap()
    };
    assert_eq!(given(&OutsideAccess::default()).await, None);
    let level = OutsideAccess {
        mcp_agent: true,
        ..OutsideAccess::default()
    };
    assert_eq!(
        given(&level).await,
        Some(
            json!({"common":"https://app.example/mcp","mcp":"https://app.example/agent/helper/mcp"})
        )
    );
    desk.fixture.app_switch(false, 20);
    assert_eq!(given(&level).await, None);
}
