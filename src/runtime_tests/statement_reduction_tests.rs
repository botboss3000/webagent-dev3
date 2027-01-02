//! Statement reduction S2 (items 3, 6 and 7): reads whose results nobody used are gone, the
//! values every caller uses are unchanged, and a broken Main Chat record still refuses where
//! the mode is decided.
use super::*;
use crate::store::session::MainNotesStoreExt;
use std::sync::atomic::{AtomicU64, Ordering};
use webagent_storage::statement_trace;

async fn counting(pool: &sqlx::SqlitePool) -> &'static AtomicU64 {
    let counter = statement_trace::counter();
    statement_trace::attach_pool(pool, counter).await.unwrap();
    counter
}

fn taken(counter: &AtomicU64) -> u64 {
    counter.swap(0, Ordering::Relaxed)
}

#[tokio::test]
async fn ability_controls_read_neither_the_agent_modes_nor_main_chat() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let engine = app.engine();
    let mode = engine.session_mode(&sid).await.unwrap();
    let (revision, visibility, state) = engine.ability_controls(&sid).await.unwrap();
    // The same values as before: the mode's revision and the unchanged visibility and state.
    assert_eq!(Some(revision), mode["revision"].as_u64());
    assert_eq!(engine.session_ability_state(&sid).await.unwrap(), state);
    assert_eq!(
        engine.session_agent_abilities(&sid).await.unwrap()["revision"],
        visibility["revision"]
    );
    // On the agent database ability_controls issues what ability_settings does (the agent's
    // abilities) and the one read of the caller's access, while session_mode still reads the
    // modes and Main Chat there.
    let agent = counting(&app.store.agent_pool).await;
    engine.ability_controls(&sid).await.unwrap();
    let controls = taken(agent);
    engine.ability_settings(&sid).await.unwrap();
    assert_eq!(controls, taken(agent) + 1);
    engine.session_mode(&sid).await.unwrap();
    assert!(
        taken(agent) >= 2,
        "session_mode reads the modes and Main Chat"
    );
}

#[tokio::test]
async fn a_broken_main_chat_record_still_refuses_where_the_mode_is_decided() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let engine = app.engine();
    sqlx::query("INSERT INTO docs(key,value) VALUES('main_chat',x'00')")
        .execute(&app.store.agent_pool)
        .await
        .unwrap();
    // session_mode reads Main Chat's schedule approval and fails closed.
    assert!(engine.session_mode(&sid).await.is_err());
    // ability_controls no longer reads it; every check that decides from the mode calls
    // session_mode itself, which still fails.
    let (revision, _, _) = engine.ability_controls(&sid).await.unwrap();
    assert_eq!(revision, 0);
}

#[tokio::test]
async fn deduplication_settings_are_the_controls_visibility_without_mode_or_state() {
    let (_root, app) = fixture().await;
    let sid = conversation(&app).await;
    let engine = app.engine();
    let (_, visibility, _) = engine.ability_controls_parts(&sid, "admin").await.unwrap();
    let settings = engine.ability_settings(&sid).await.unwrap();
    // The undecorated controls parts are the settings deduplication reads; the capability
    // decoration that replaces the visibility map is the only difference.
    assert_eq!(settings, visibility);
    // The fingerprint keeps its value from the same setting.
    let fingerprint = engine
        .dedup_config_fingerprint("shared_default", &sid)
        .await
        .unwrap();
    assert_eq!(
        fingerprint,
        engine
            .dedup_config_fingerprint("shared_default", &sid)
            .await
            .unwrap()
    );
    // A broken Main Chat record does not break deduplication, which never read it, and the
    // mode check still refuses (previous test).
    sqlx::query("INSERT INTO docs(key,value) VALUES('main_chat',x'00')")
        .execute(&app.store.agent_pool)
        .await
        .unwrap();
    assert_eq!(engine.ability_settings(&sid).await.unwrap(), settings);
}

#[tokio::test]
async fn main_chat_state_is_one_statement_when_nothing_is_pending() {
    let (_root, app) = fixture().await;
    let store = app.store.for_agent("shared_default").await.unwrap();
    let agent = counting(&app.store.agent_pool).await;
    let empty = store.main_chat_state().await.unwrap();
    assert_eq!(taken(agent), 1);
    assert_eq!(empty["agent_id"], "shared_default");
    // A stored state with every note already emitted: still one statement, same value.
    let mut state = empty.clone();
    state["notes_version"] = json!(2);
    state.as_object_mut().unwrap().remove("agent_id");
    for (key, value) in [
        ("main_chat", state.clone()),
        ("main_notes_emitted", json!(2)),
    ] {
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
            .bind(key)
            .bind(store.seal(&value).unwrap())
            .execute(&app.store.agent_pool)
            .await
            .unwrap();
    }
    taken(agent);
    let read = store.main_chat_state().await.unwrap();
    assert_eq!(taken(agent), 1);
    assert_eq!(read["notes_version"], 2);
    assert_eq!(read["agent_id"], "shared_default");
    // Notes not yet emitted take the emitting path as before and move the high-water mark.
    state["notes_version"] = json!(3);
    sqlx::query("UPDATE docs SET value=? WHERE key='main_chat'")
        .bind(store.seal(&state).unwrap())
        .execute(&app.store.agent_pool)
        .await
        .unwrap();
    store.main_chat_state().await.unwrap();
    let emitted: Vec<u8> =
        sqlx::query_scalar("SELECT value FROM docs WHERE key='main_notes_emitted'")
            .fetch_one(&app.store.agent_pool)
            .await
            .unwrap();
    assert_eq!(store.unseal(&emitted).unwrap(), json!(3));
}

/// #693: every account asks every 10 seconds which agents take repository notices, so an agent's
/// database is read for it only after its file changed.
#[tokio::test]
async fn the_repository_notice_setting_is_read_only_after_a_change() {
    use webagent_administration_host::AdministrationHost;
    let (_root, app) = fixture().await;
    let host = crate::tools::administrator::Host(&app);
    let asked = || async { host.repository_notice_agents().await.unwrap().unwrap() };
    // The first answer may store the plain flag, which is a change of its own.
    assert!(asked().await.is_empty());
    asked().await;
    let agent = counting(&app.store.agent_pool).await;
    assert!(asked().await.is_empty());
    assert_eq!(taken(agent), 0, "nothing changed, nothing read");
    sqlx::query("UPDATE repository_notice_optin SET opted_in=1")
        .execute(&app.store.agent_pool)
        .await
        .unwrap();
    assert!(asked().await.contains("shared_default"));
}
