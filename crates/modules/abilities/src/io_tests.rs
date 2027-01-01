//! Owned public fixtures exercise library IO and cache algorithms, not foreign authority.
use super::*;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    sync::Arc,
};
thread_local! {static SOURCE:RefCell<Option<PathBuf>>=const {RefCell::new(None)};static OPTIONAL:RefCell<Option<PathBuf>>=const {RefCell::new(None)};}
thread_local! {static TIER:std::cell::Cell<bool>=const {std::cell::Cell::new(true)};}
thread_local! {static LIVE:RefCell<std::collections::HashSet<String>>=RefCell::new(Default::default());}
#[derive(Clone)]
struct Fixture;
impl Host for Fixture {
    fn selected_source() -> Result<Option<PathBuf>> {
        Ok(SOURCE.with(|v| v.borrow().clone()))
    }
    fn native_schemas_for_catalog(_: &Path, _: bool) -> Result<Vec<Value>> {
        Ok(vec![])
    }
    fn native_schemas_without_administrator() -> Vec<Value> {
        vec![]
    }
    fn native_schemas() -> Vec<Value> {
        vec![json!({"name":"reserved_native"})]
    }
    fn administrator_supported(_: &str) -> bool {
        false
    }
    fn module_known(_: &str) -> bool {
        false
    }
    fn module_enabled(_: &str) -> bool {
        false
    }
    fn optimization_folder() -> PathBuf {
        OPTIONAL.with(|v| v.borrow().clone()).unwrap_or_default()
    }
    fn optimization_declaration() -> Result<Option<(String, Value)>> {
        let Some(path) = OPTIONAL.with(|v| v.borrow().clone()) else {
            return Ok(None);
        };
        let bytes = std::fs::read(path.join("optimization.json"))?;
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|_| anyhow!("Invalid fixture optional declaration"))?;
        Ok(Some((hex::encode(Sha256::digest(&bytes)), value)))
    }
    fn optimization_installed() -> bool {
        true
    }
    fn optimization_generation() -> Option<String> {
        Self::optimization_declaration()
            .ok()
            .flatten()
            .map(|(g, _)| g)
    }
    fn optimization_guidance() -> Option<String> {
        Some("Owned fixture guidance".into())
    }
    fn mcp_installed() -> bool {
        false
    }
    fn administrator_tier() -> bool {
        TIER.with(std::cell::Cell::get)
    }
    fn live_tool_names() -> std::collections::HashSet<String> {
        LIVE.with(|live| live.borrow().clone())
    }
}

/// LOOP-CPU fix 1: the live optional tools (modules, MCP) are read for every catalog view and
/// never kept. A tool whose module was removed or whose MCP server went away between two steps
/// is installed in the first view and not in the second; an unknown name is never installed.
#[test]
fn live_tools_are_read_for_each_view_and_never_kept() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("Custom/live_fixture");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("live_fixture.json"),
        json!({"display_name":"Live fixture","kind":"ability","description":"Live tool fixture",
            "readiness":"ready","tools":["live_tool"]})
        .to_string(),
    )
    .unwrap();
    LIVE.with(|live| *live.borrow_mut() = ["live_tool".to_owned()].into());
    let catalog = Catalog::<Fixture>::load(root.path()).unwrap();
    let (none, loaded) = (json!({}), json!([]));
    // First step: the module (or MCP server) offers the tool.
    assert!(catalog.tool_gates(&none, &none, &loaded)["live_tool"].installed);
    assert!(catalog.tool_gate("live_tool", &none, &none, &loaded).0);
    assert!(Catalog::<Fixture>::tool_supported_now("live_tool"));
    // Removed before the next step: the same catalog no longer installs it.
    LIVE.with(|live| live.borrow_mut().clear());
    assert!(!catalog.tool_gates(&none, &none, &loaded)["live_tool"].installed);
    assert!(!catalog.tool_gate("live_tool", &none, &none, &loaded).0);
    assert!(!Catalog::<Fixture>::tool_supported_now("live_tool"));
    // Back again: installed again, nothing was kept in between.
    LIVE.with(|live| *live.borrow_mut() = ["live_tool".to_owned()].into());
    assert!(catalog.tool_gates(&none, &none, &loaded)["live_tool"].installed);
    LIVE.with(|live| live.borrow_mut().clear());
    for unknown in ["unknown_tool", "", "live_too", "live_tool_"] {
        assert!(
            !Catalog::<Fixture>::tool_supported_now(unknown),
            "{unknown}"
        );
    }
}

/// Without the Administrator tier the catalog skips that group: its abilities, which would
/// have no installed adapters, neither load nor fail the catalog.
#[test]
fn a_build_without_the_administrator_tier_skips_its_group() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("Administrator/build_tools");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("build_tools.json"),
        json!({"display_name":"Build tools","kind":"ability","description":"Pack fixture",
            "readiness":"ready","tools":["build_work"]})
        .to_string(),
    )
    .unwrap();
    assert!(Catalog::<Fixture>::load(root.path()).is_err());
    TIER.with(|tier| tier.set(false));
    let catalog = Catalog::<Fixture>::load(root.path());
    TIER.with(|tier| tier.set(true));
    assert!(!catalog.unwrap().known("build_tools"));
}
/// LOOP-CPU fix 2: the run step reads what decides "installed" once (`step_presence`) and
/// passes it to its selection, gates, description and guidance. (2) A module removed or an MCP
/// server gone between two steps is absent in the second step: nothing is kept across steps.
/// (3) Within one step the description and the gates come from the same set, even when the live
/// tools change halfway through that step.
#[test]
fn one_step_reads_presence_once_and_the_next_step_reads_it_again() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("Custom/live_fixture");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("live_fixture.json"),
        json!({"display_name":"Live fixture","kind":"ability","description":"Live tool fixture",
            "readiness":"ready","tools":["live_tool"]})
        .to_string(),
    )
    .unwrap();
    LIVE.with(|live| *live.borrow_mut() = ["live_tool".to_owned()].into());
    let catalog = Catalog::<Fixture>::load(root.path()).unwrap();
    let (none, loaded) = (json!({}), json!([]));
    let listed = |entries: &[Value]| entries.iter().any(|entry| entry["id"] == "live_fixture");
    // Step 1: the module (or MCP server) offers the tool.
    let step = Catalog::<Fixture>::step_presence();
    let state = catalog.selected_state_in(&none, &none, &loaded, &step);
    // (3) The tool goes away halfway through step 1: the step's description and gates still
    // agree with each other (both from the step's one read)...
    LIVE.with(|live| live.borrow_mut().clear());
    let gates = catalog.tool_gates_in(&none, &state, &loaded, &step);
    let entries = catalog.catalog_with_in(&none, &state, &step);
    assert!(gates["live_tool"].installed);
    assert!(listed(&entries));
    // ...while a separate fresh read in the middle of the step would already disagree.
    assert!(!catalog.tool_gates(&none, &state, &loaded)["live_tool"].installed);
    // (2) Step 2 reads again: the removed tool is absent from gates and description.
    let next = Catalog::<Fixture>::step_presence();
    let state = catalog.selected_state_in(&none, &none, &loaded, &next);
    assert!(!catalog.tool_gates_in(&none, &state, &loaded, &next)["live_tool"].installed);
    assert!(!listed(&catalog.catalog_with_in(&none, &state, &next)));
    // Back again in step 3: present again; nothing was kept from step 2 either.
    LIVE.with(|live| *live.borrow_mut() = ["live_tool".to_owned()].into());
    let third = Catalog::<Fixture>::step_presence();
    assert!(catalog.tool_gates_in(&none, &state, &loaded, &third)["live_tool"].installed);
    assert!(listed(&catalog.catalog_with_in(&none, &state, &third)));
    LIVE.with(|live| live.borrow_mut().clear());
}
fn package(root: &Path) -> PathBuf {
    let path = root.join("Custom/fixture_echo");
    std::fs::create_dir_all(path.join("skills")).unwrap();
    for (name, body) in [
        (
            "fixture_echo.json",
            json!({"display_name":"Fixture echo","kind":"ability","description":"Owned fixture","readiness":"ready","tools":["fixture_echo"]}),
        ),
        (
            "plugin.json",
            json!({"id":"fixture_echo","dispatch":"isolated","protocol":1,"interface":1,"runtime":"python3","entrypoint":"runner.py","effect":"write","tools":["fixture_echo"],"build":{"inputs":["runner.py","helper.py"],"assets":["skills/fixture_echo.skill.md","tools/fixture_echo/fixture_echo.tool.json"]}}),
        ),
        (
            "tools/fixture_echo/fixture_echo.tool.json",
            json!({"name":"fixture_echo","description":"Echo fixture","effect":"write","parameters":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"],"additionalProperties":false}}),
        ),
    ] {
        std::fs::create_dir_all(path.join(name).parent().unwrap()).unwrap();
        std::fs::write(path.join(name), serde_json::to_vec(&body).unwrap()).unwrap();
    }
    std::fs::create_dir_all(path.join("skills")).unwrap();
    std::fs::write(
        path.join("skills/fixture_echo.skill.md"),
        "Original guidance",
    )
    .unwrap();
    std::fs::write(path.join("runner.py"), "print('fixture')").unwrap();
    std::fs::write(path.join("helper.py"), "VALUE=1").unwrap();
    path
}
#[test]
fn real_package_io_pins_generation_and_withdraws_invalid_selected_publication() {
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("first");
    let catalogs = first.join("abilities");
    let path = package(&catalogs);
    SOURCE.with(|s| *s.borrow_mut() = Some(first));
    let cache = CatalogCache::<Fixture>::default();
    let fallback = Arc::new(Catalog::<Fixture>::empty());
    let current = cache.current(&fallback).unwrap();
    let binding = current.plugin_binding("fixture_echo").unwrap();
    assert!(matches!(
        package::prepare_invocation(
            &current,
            "fixture_echo",
            &json!({"text":"safe"}),
            "fixture-id",
            &binding
        )
        .unwrap(),
        package::Invocation::Ready { .. }
    ));
    assert!(matches!(
        package::prepare_invocation(
            &current,
            "fixture_echo",
            &json!({"text":true}),
            "fixture-id",
            &binding
        )
        .unwrap(),
        package::Invocation::Denied(_)
    ));
    let declaration = path.join("plugin.json");
    let original = std::fs::read(&declaration).unwrap();
    std::fs::remove_file(&declaration).unwrap();
    std::os::unix::fs::symlink(path.join("missing-plugin"), &declaration).unwrap();
    assert!(Catalog::<Fixture>::load_snapshot(&catalogs).is_err());
    assert!(package::prepare_invocation(
        &current,
        "fixture_echo",
        &json!({"text":"safe"}),
        "fixture-id",
        &binding
    )
    .is_err());
    std::fs::remove_file(&declaration).unwrap();
    std::fs::write(&declaration, original).unwrap();
    std::fs::write(path.join("helper.py"), "VALUE=2").unwrap();
    assert!(matches!(
        package::prepare_invocation(
            &current,
            "fixture_echo",
            &json!({"text":"safe"}),
            "fixture-id",
            &binding
        )
        .unwrap(),
        package::Invocation::Denied(_)
    ));
    let second = root.path().join("second");
    std::fs::create_dir_all(second.join("abilities/Custom/bad")).unwrap();
    std::fs::write(second.join("abilities/Custom/bad/bad.json"), b"invalid").unwrap();
    SOURCE.with(|s| *s.borrow_mut() = Some(second));
    assert!(cache.current(&fallback).is_err());
    SOURCE.with(|s| *s.borrow_mut() = Some(root.path().join("missing")));
    assert!(cache.current(&fallback).is_err());
    assert!(Catalog::<Fixture>::load_snapshot(&root.path().join("absent")).is_err());
    SOURCE.with(|s| *s.borrow_mut() = None);
}
#[test]
fn unconfigured_optional_metadata_edits_refresh_without_loading_empty_fallback() {
    let root = tempfile::tempdir().unwrap();
    let optional = tempfile::tempdir().unwrap();
    package(root.path());
    let path = optional.path().join("optimization.json");
    let mut declaration = json!({"display_name":"Original optional title","kind":"ability","description":"Owned optional fixture","readiness":"ready","tools":["performance_work"]});
    std::fs::write(&path, serde_json::to_vec(&declaration).unwrap()).unwrap();
    OPTIONAL.with(|s| *s.borrow_mut() = Some(optional.path().to_owned()));
    let fallback = Arc::new(Catalog::<Fixture>::load(root.path()).unwrap());
    let cache = CatalogCache::<Fixture>::default();
    assert!(Arc::ptr_eq(&cache.current(&fallback).unwrap(), &fallback));
    declaration["display_name"] = json!("Updated optional title");
    std::fs::write(&path, serde_json::to_vec(&declaration).unwrap()).unwrap();
    let next = cache.current(&fallback).unwrap();
    assert_ne!(next.version(), fallback.version());
    assert_eq!(
        next.configuration_catalog(&json!({}))
            .iter()
            .find(|entry| entry["id"] == "optimization")
            .unwrap()["name"],
        json!("Updated optional title")
    );
    assert!(Arc::ptr_eq(&cache.current(&fallback).unwrap(), &next));
    std::fs::write(&path, b"invalid").unwrap();
    assert!(cache.current(&fallback).is_err());
    let empty = Arc::new(Catalog::<Fixture>::empty());
    assert!(Arc::ptr_eq(&cache.current(&empty).unwrap(), &empty));
    std::fs::write(&path, serde_json::to_vec(&declaration).unwrap()).unwrap();
    assert!(Arc::ptr_eq(&cache.current(&fallback).unwrap(), &next));
    OPTIONAL.with(|s| *s.borrow_mut() = None);
    let removed = cache.current(&fallback).unwrap();
    assert!(!removed
        .configuration_catalog(&json!({}))
        .iter()
        .any(|entry| entry["id"] == "optimization"));
    OPTIONAL.with(|s| *s.borrow_mut() = Some(optional.path().to_owned()));
    assert!(Arc::ptr_eq(&cache.current(&fallback).unwrap(), &next));
    OPTIONAL.with(|s| *s.borrow_mut() = None);
}
#[test]
fn unchanged_publication_reuses_its_catalog_and_a_new_one_loads() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    package(first.path());
    package(second.path());
    let loaded = Catalog::<Fixture>::load_snapshot(first.path()).unwrap();
    // Published revisions are immutable, so a same-revision request does not reread disk.
    std::fs::write(
        first.path().join("Custom/fixture_echo/fixture_echo.json"),
        b"invalid",
    )
    .unwrap();
    assert_eq!(
        loaded.snapshot_current(first.path()).unwrap().version(),
        loaded.version()
    );
    let next = loaded.snapshot_current(second.path()).unwrap();
    assert_eq!(next.snapshot_root(), second.path());
    assert!(next.published() && next.known("fixture_echo"));
}

/// #969: null for an argument the schema does not require reaches the plugin as "not given", at
/// every level; a required null, an unknown one and one inside a list are still refused.
#[test]
fn a_plugin_never_sees_null_for_an_optional_argument() {
    let root = tempfile::tempdir().unwrap();
    let catalogs = root.path().join("abilities");
    let path = package(&catalogs);
    std::fs::write(
        path.join("tools/fixture_echo/fixture_echo.tool.json"),
        serde_json::to_vec(&json!({"name":"fixture_echo","description":"Echo fixture","effect":"write","parameters":{"type":"object","properties":{
            "text":{"type":"string"},
            "file":{"type":"string","minLength":1},
            "nothing":{"type":"null"},
            "rows":{"type":"array","items":{"type":"object","properties":{"id":{"type":"integer"},"harm":{"type":"string","enum":["none"]}},"required":["id"],"additionalProperties":false}}
        },"required":["text"],"additionalProperties":false}})).unwrap(),
    )
    .unwrap();
    let catalog = Catalog::<Fixture>::load(&catalogs).unwrap();
    let binding = catalog.plugin_binding("fixture_echo").unwrap();
    let call = |args: Value| {
        package::prepare_invocation(&catalog, "fixture_echo", &args, "fixture-id", &binding)
            .unwrap()
    };
    for (sent, seen) in [
        (json!({"text":"a","file":null}), json!({"text":"a"})),
        (
            json!({"text":"a","rows":[{"id":1,"harm":null},{"id":2,"harm":"none"}]}),
            json!({"text":"a","rows":[{"id":1},{"id":2,"harm":"none"}]}),
        ),
        (json!({"text":"a","rows":null}), json!({"text":"a"})),
        // The schema itself allows this null, so it is a value.
        (
            json!({"text":"a","nothing":null}),
            json!({"text":"a","nothing":null}),
        ),
    ] {
        match call(sent) {
            package::Invocation::Ready { args, .. } => assert_eq!(args, seen),
            package::Invocation::Denied(value) => panic!("{value}"),
        }
    }
    for (sent, named) in [
        (json!({"text":null}), "`text` has the wrong"),
        (json!({"text":"a","other":null}), "unknown argument `other`"),
        (json!({"text":"a","rows":[null]}), "`rows` has the wrong"),
        (
            json!({"text":"a","rows":[{"id":null}]}),
            "`rows` has the wrong",
        ),
    ] {
        match call(sent) {
            package::Invocation::Denied(value) => {
                assert!(value["output"].as_str().unwrap().contains(named), "{value}")
            }
            package::Invocation::Ready { args, .. } => panic!("{args}"),
        }
    }
}
