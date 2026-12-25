use super::*;
use crate::tests::{Fixture, AGENT, RESOURCE, T0, VERIFIER};
use crate::{exchange, issue_code, Exchange};
use webagent_access_host_storage::CapabilityStore;
use webagent_outside_agents::Way;

/// Every way open for the member level.
async fn fixture() -> Fixture {
    let fixture = Fixture::new().await;
    let levels = fixture.store.capability_levels(AGENT).await.unwrap();
    let mut level = levels.levels["member"].clone();
    level.outside_access.a2a = true;
    level.outside_access.mcp_agent = true;
    level.outside_access.mcp_tools = true;
    fixture
        .store
        .save_capability_level(AGENT, level, levels.revision)
        .await
        .unwrap();
    fixture
}

/// A connection of client `client` through `way`.
async fn connect(fixture: &Fixture, client: &str, way: Way) -> Connection {
    let mut approved = fixture.approved().await;
    approved.way = way;
    approved.client.client_id = format!("https://{client}/client.json");
    approved.client.host = client.into();
    let store = &fixture.store;
    let code = issue_code(store, &approved, T0).await.unwrap();
    let sent = Exchange {
        code: &code,
        client_id: &approved.client.client_id,
        redirect_uri: &approved.redirect_uri,
        verifier: VERIFIER,
        resource: RESOURCE,
    };
    exchange(store, &sent, T0).await.unwrap().unwrap();
    let id: String =
        sqlx::query_scalar("SELECT id FROM outside_connections ORDER BY rowid DESC LIMIT 1")
            .fetch_one(&store.app_pool)
            .await
            .unwrap();
    connection(store, &id).await.unwrap().unwrap()
}

fn chat(connection: &Connection) -> Value {
    json!({"agent_id":connection.agent_id,"outside_agent":{"name":"Client",
        "way":connection.way.as_str(),"connection_id":connection.id}})
}

async fn refused(person: &StorageStore, connection: &Connection) -> Option<String> {
    let mut tx = person.pool.begin().await.unwrap();
    held(person, &mut tx, connection).await.unwrap()
}

#[tokio::test]
async fn a_stop_holds_every_way_and_connection_of_that_client_alone() {
    let fixture = fixture().await;
    let person = fixture.store.for_user(&fixture.user).await.unwrap();
    let tools = connect(&fixture, "one.example", Way::McpTools).await;
    let asks = connect(&fixture, "one.example", Way::A2a).await;
    let other = connect(&fixture, "two.example", Way::McpTools).await;
    assert_eq!(refused(&person, &tools).await, None);

    let mut stop = stopped(&person, "s", &chat(&tools), Vec::new())
        .await
        .unwrap();
    let mut both = vec![tools.id.clone(), asks.id.clone()];
    stop.sort();
    both.sort();
    assert_eq!(stop, both);
    let request = refused(&person, &tools).await.expect("held");
    assert_eq!(refused(&person, &asks).await, Some(request.clone()));
    assert_eq!(refused(&person, &other).await, None);
    // A connection it makes afterwards is held too.
    let later = connect(&fixture, "one.example", Way::McpAgent).await;
    assert_eq!(refused(&person, &later).await, Some(request.clone()));

    // Every chat of the client shows the request; one of another client does not.
    for of in [&tools, &asks, &later] {
        let shown = held_in(&person, "another", &chat(of)).await.unwrap();
        assert_eq!(shown, Some(request.clone()));
    }
    let shown = held_in(&person, "another", &chat(&other)).await.unwrap();
    assert_eq!(shown, None);

    release(&person, &request).await.unwrap();
    assert_eq!(refused(&person, &later).await, None);
    assert_eq!(held_in(&person, "s", &chat(&tools)).await.unwrap(), None);
}

#[tokio::test]
async fn a_chat_whose_first_connection_is_gone_is_stopped_through_its_runs() {
    let fixture = fixture().await;
    let person = fixture.store.for_user(&fixture.user).await.unwrap();
    let renewed = connect(&fixture, "one.example", Way::A2a).await;
    let old = json!({"agent_id":AGENT,"outside_agent":{"name":"Client","way":"a2a",
        "connection_id":"deleted"}});
    let stop = stopped(&person, "s", &old, vec![renewed.id.clone()]).await;
    let mut both = vec!["deleted".to_owned(), renewed.id.clone()];
    both.sort();
    assert_eq!(stop.unwrap(), both);
    let request = refused(&person, &renewed).await;
    assert!(request.is_some());
    assert_eq!(held_in(&person, "s", &old).await.unwrap(), request);
}

#[tokio::test]
async fn another_persons_connection_is_never_held() {
    let fixture = fixture().await;
    let connection = connect(&fixture, "one.example", Way::A2a).await;
    let admin = fixture.store.for_user("admin").await.unwrap();
    stopped(&admin, "s", &chat(&connection), Vec::new())
        .await
        .unwrap();
    assert!(standing(&admin).await.unwrap().is_empty());
}
