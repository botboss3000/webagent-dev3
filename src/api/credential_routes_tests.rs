//! The route table covers every registered route, and its widget entries stay inside the
//! chat. The routes are read from the router sources: axum cannot list a built router.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Where each router's routes are mounted. A region of a file starts at its marker and runs to
/// the next marker of the same file. `None` = not served over HTTP (the native Core tools
/// router, and the messaging layer's own region in `mod.rs`, which has no routes of its own).
/// `signed` = behind the identity middleware (`auth`).
const MOUNTS: &[(&str, &str, Option<&str>, bool)] = &[
    (
        "src/api/mod.rs",
        "fn host_admin_routes",
        Some("/api/v3"),
        true,
    ),
    ("src/api/mod.rs", "let event_aliases", Some(""), true),
    ("src/api/mod.rs", "let messaging", None, false),
    ("src/api/mod.rs", "let admin_api", Some("/api/v3"), true),
    ("src/api/mod.rs", "let web =", Some(""), false),
    (
        "src/api/mod.rs",
        "pub(crate) fn core_tools_router",
        None,
        false,
    ),
    (
        "src/api/user.rs",
        "pub(crate) fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "src/api/user.rs",
        "pub(crate) fn messaging_router()",
        Some("/api/v3/admin/messaging"),
        false,
    ),
    (
        "src/api/administrator.rs",
        "fn session_router",
        Some("/api/v3"),
        true,
    ),
    (
        "src/api/app_defaults.rs",
        "fn admin_router",
        Some("/api/v3"),
        true,
    ),
    (
        "src/api/build_dashboard.rs",
        "fn admin_router",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/administration/host/api/performance.rs",
        "fn admin_router",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/administration/host/api/build_audits.rs",
        "fn admin_router",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/administration/host/api/lessons.rs",
        "fn admin_router",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/administration/host/api/live_preview.rs",
        "fn admin_router",
        Some("/api/v3"),
        true,
    ),
    (
        "src/api/agent_members.rs",
        "pub fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "src/api/system.rs",
        "pub(crate) fn router()",
        Some("/api/v3/admin/system"),
        true,
    ),
    (
        "src/api/service_admin.rs",
        "pub(crate) fn router()",
        Some("/api/v3/admin/services"),
        true,
    ),
    (
        "src/diagnostics_plugin/mod.rs",
        "pub(crate) fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "src/diagnostics_plugin/ui_trace.rs",
        "fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/chat/host/api/people_messages.rs",
        "pub(super) fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/chat/host/api/shared_chat.rs",
        "pub fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/chat/host/api/shared_staff.rs",
        "pub(super) fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/access/app/src/phase3_api.rs",
        "pub fn router()",
        Some("/api/v3/admin/access"),
        true,
    ),
    (
        "crates/modules/access/app/src/billing/owner_routes.rs",
        "pub fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/access/app/src/billing/admin_routes.rs",
        "pub fn admin_router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/access/app/src/owner_dashboard.rs",
        "pub fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/access/app/src/guest_archive.rs",
        "pub fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/administration/host/api/supply_chain.rs",
        "fn router(",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/agents/host/api.rs",
        "pub fn router()",
        Some("/api/v3/models"),
        true,
    ),
    (
        "crates/modules/agents/host/api.rs",
        "pub fn admin_router()",
        Some("/api/v3/admin/access"),
        true,
    ),
    (
        "crates/modules/models/host/api/selection.rs",
        "pub fn router()",
        Some("/api/v3/models"),
        true,
    ),
    (
        "crates/modules/models/host/api/platform_catalog.rs",
        "pub fn router()",
        Some("/api/v3/admin/models/catalog"),
        true,
    ),
    (
        "crates/modules/issue_reporting/host/api.rs",
        "pub(crate) fn router()",
        Some("/api/v3/admin/issues"),
        true,
    ),
    (
        "crates/modules/issue_reporting/host/api.rs",
        "pub(crate) fn proposals_router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/issue_reporting/host/api.rs",
        "pub(crate) fn script_errors_router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/webapp/src/pages.rs",
        "pub fn routes",
        Some(""),
        false,
    ),
    (
        "crates/modules/notifications/messages/host/src/announcement_routes.rs",
        "pub(crate) fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/notifications/messages/host/src/announcement_routes.rs",
        "pub(crate) fn admin_router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/notifications/messages/host/src/routes.rs",
        "pub fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/notifications/messages/host/src/routes.rs",
        "pub fn admin_router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/notifications/push/src/routes.rs",
        "pub fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/notifications/push/src/routes.rs",
        "pub fn admin_router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/notifications/push/src/routes.rs",
        "pub fn public_router()",
        Some("/api/v3"),
        false,
    ),
    (
        "crates/modules/outside_agents/protocols/src/a2a.rs",
        "pub fn a2a_router",
        Some(""),
        false,
    ),
    (
        "crates/modules/outside_agents/host/src/routes.rs",
        "pub fn public_router()",
        Some(""),
        false,
    ),
    (
        "crates/modules/outside_agents/host/src/routes.rs",
        "pub fn signed_in_router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/browser/relay/src/lib.rs",
        "pub fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/browser/relay/src/lib.rs",
        "pub fn public_router()",
        Some("/api/v3"),
        false,
    ),
    (
        "crates/modules/shop/host/src/lib.rs",
        "pub fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/client_pass/host/src/connection.rs",
        "pub fn router()",
        Some("/api/v3"),
        true,
    ),
    (
        "crates/modules/outside_agents/host/src/handover.rs",
        "pub(crate) fn router()",
        Some(""),
        false,
    ),
    (
        "crates/modules/outside_agents/protocols/src/mcp/mod.rs",
        "pub(crate) fn router",
        Some(""),
        false,
    ),
];

/// The source without its `#[cfg(test)] mod … { … }` blocks (test servers register routes too).
fn without_tests(mut source: String) -> String {
    while let Some(start) = source.find("#[cfg(test)]\nmod ") {
        let Some(open) = source[start..].find('{').map(|i| start + i) else {
            break;
        };
        let mut depth = 0;
        let mut end = source.len();
        for (i, c) in source[open..].char_indices() {
            match c {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        end = open + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        source.replace_range(start..end, "");
    }
    source
}

/// Each `.route("pattern", …)` in `text`: the pattern and the methods named in its call.
fn routes_in(text: &str) -> Vec<(String, BTreeSet<&'static str>)> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find(".route(") {
        rest = &rest[at + ".route(".len()..];
        let Some(literal) = rest.trim_start().strip_prefix('"') else {
            continue;
        };
        let Some(close) = literal.find('"') else {
            break;
        };
        let pattern = literal[..close].to_owned();
        let call = &literal[close + 1..];
        let mut depth = 0;
        let mut end = call.len();
        for (i, c) in call.char_indices() {
            match c {
                '(' => depth += 1,
                ')' if depth == 0 => {
                    end = i;
                    break;
                }
                ')' => depth -= 1,
                _ => {}
            }
        }
        let call = &call[..end];
        let mut methods = BTreeSet::new();
        for (name, method) in [
            ("get(", "GET"),
            ("post(", "POST"),
            ("put(", "PUT"),
            ("patch(", "PATCH"),
            ("delete(", "DELETE"),
        ] {
            let mut search = call;
            while let Some(i) = search.find(name) {
                let before = search[..i].chars().last();
                if before.is_none_or(|c| !(c.is_alphanumeric() || c == '_')) {
                    methods.insert(method);
                }
                search = &search[i + name.len()..];
            }
        }
        found.push((pattern, methods));
    }
    found
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|name| name != "target") {
                rust_files(&path, out);
            }
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// Every registered route: full pattern → (methods, behind the identity middleware).
pub(crate) fn registered() -> BTreeMap<String, (BTreeSet<&'static str>, bool)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut routes: BTreeMap<String, (BTreeSet<&'static str>, bool)> = BTreeMap::new();
    let files: BTreeSet<&str> = MOUNTS.iter().map(|mount| mount.0).collect();
    for file in &files {
        let source = without_tests(std::fs::read_to_string(root.join(file)).unwrap());
        let mut regions: Vec<_> = MOUNTS
            .iter()
            .filter(|mount| mount.0 == *file)
            .map(|mount| {
                let start = source
                    .find(mount.1)
                    .unwrap_or_else(|| panic!("{file}: marker `{}` moved; update MOUNTS", mount.1));
                (start, mount.2, mount.3)
            })
            .collect();
        regions.sort_by_key(|region| region.0);
        for (i, (start, prefix, signed)) in regions.iter().enumerate() {
            let end = regions.get(i + 1).map_or(source.len(), |next| next.0);
            let found = routes_in(&source[*start..end]);
            let Some(prefix) = prefix else {
                continue;
            };
            for (pattern, methods) in found {
                let full = if pattern.starts_with("/api/v3") {
                    pattern
                } else if pattern == "/" && !prefix.is_empty() {
                    (*prefix).to_owned()
                } else {
                    format!("{prefix}{pattern}")
                };
                let entry = routes
                    .entry(full)
                    .or_insert_with(|| (BTreeSet::new(), *signed));
                entry.0.extend(methods);
                entry.1 |= *signed;
            }
        }
    }
    // A router in any other file must be mounted above (or be a test server).
    let mut sources = Vec::new();
    rust_files(&root.join("src"), &mut sources);
    rust_files(&root.join("crates"), &mut sources);
    for path in sources {
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if files.contains(relative.as_str()) || relative.ends_with("tests.rs") {
            continue;
        }
        let source = without_tests(std::fs::read_to_string(&path).unwrap());
        // Model transports and test helpers stand up fake provider servers, never app routes.
        let fake_servers = relative.starts_with("crates/modules/models/src/transport/");
        assert!(
            fake_servers || routes_in(&source).is_empty(),
            "{relative} registers routes: add it to MOUNTS and classify its routes in ROUTES"
        );
    }
    routes
}

#[test]
fn push_routes_are_for_people_and_the_stop_route_is_public() {
    let row = |path: &str| {
        ROUTES
            .iter()
            .find(|route| route.path == path)
            .unwrap_or_else(|| panic!("{path} is classified"))
    };
    for path in [
        "/api/v3/push",
        "/api/v3/push/device",
        "/api/v3/push/devices",
        "/api/v3/push/devices/{id}",
        "/api/v3/admin/push/new-key",
    ] {
        let route = row(path);
        assert!(
            route.widget.is_empty() && !route.agent_browser && !route.public,
            "{path}: only a person's own sign-in may call it"
        );
    }
    let stop = row("/api/v3/push/stop");
    assert!(stop.public && stop.widget.is_empty() && !stop.agent_browser);
}

#[test]
fn callback_routes_refuse_restricted_credentials() {
    let route = ROUTES
        .iter()
        .find(|route| route.path == "/api/v3/sessions/{id}/callback")
        .expect("the callback route is classified");
    assert!(
        route.widget.split_whitespace().next().is_none(),
        "widget credentials must not reach the callback route"
    );
    assert!(!route.agent_browser, "agent browsers must not read it");
    assert!(!route.public, "the callback route is never public");
}

#[test]
fn every_route_is_classified() {
    let registered = registered();
    assert!(
        registered.len() > 250,
        "the source scan found too few routes"
    );
    let table: BTreeMap<&str, &Route> = ROUTES.iter().map(|route| (route.path, route)).collect();
    assert_eq!(table.len(), ROUTES.len(), "a route has two rows");
    let unclassified: Vec<_> = registered
        .keys()
        .filter(|path| !table.contains_key(path.as_str()))
        .collect();
    assert!(
        unclassified.is_empty(),
        "decide which credential kinds may call these routes (widget methods, agent-browser \
         read) and add a row to ROUTES: {unclassified:?}"
    );
    let stale: Vec<_> = table
        .keys()
        .filter(|path| !registered.contains_key(**path))
        .collect();
    assert!(stale.is_empty(), "ROUTES rows with no route: {stale:?}");
    for (path, (methods, signed)) in &registered {
        let route = table[path.as_str()];
        assert_eq!(
            route.public, !signed,
            "{path}: public flag differs from where it is mounted"
        );
        for method in route.widget.split_whitespace() {
            assert!(
                methods.contains(method),
                "{path}: {method} is not registered"
            );
        }
        if route.agent_browser {
            assert!(methods.contains("GET"), "{path}: agent browsers only read");
        }
    }
}

/// A draft check reads the administrator's pages, but never what signs somebody in, connects a
/// service, approves something or holds another person's or chat's words.
#[test]
fn a_draft_check_reads_pages_but_no_keys_approvals_or_other_conversations() {
    let own = serde_json::json!(["s-1"]);
    let may = |matched: &str, path: &str| draft_browser_may_read(Some(matched), path, &own);
    for path in ["/api/v3/admin/builds", "/api/v3/status", "/api/v3/auth/me"] {
        assert!(may(path, path), "{path}");
    }
    let events = "/api/v3/sessions/{id}/events";
    assert!(may(events, "/api/v3/sessions/s-1/events"));
    assert!(may(events, "/sessions/s-1/events"));
    for other in [
        "/api/v3/sessions/s-2/events",
        "/api/v3/sessions/%73-1/events",
        "/api/v3/sessions//events",
    ] {
        assert!(!may(events, other), "{other}");
    }
    assert!(!may("/api/v3/sessions/search", "/api/v3/sessions/search"));
    assert!(!draft_browser_may_read(None, "/x", &own));
    let registered = registered();
    for route in ROUTES
        .iter()
        .filter(|route| route.draft || route.agent_browser)
    {
        assert!(
            registered[route.path].0.contains("GET"),
            "{}: `.draft()` is for routes with a GET (src/api/route_guard_table.rs)",
            route.path
        );
        for refused in [
            "credentials",
            "credential",
            "vault",
            "token",
            "api-key",
            "keys",
            "encryption",
            "authorization",
            "pairing",
            "second-factors",
            "passkeys",
            "saved-approvals",
            "host",
            "mail",
            "mcp",
            "repository-connections",
            "event-readers",
            "file-manager",
            "guest-archives",
            "devices",
        ] {
            assert!(
                !route.path.split('/').any(|part| part == refused),
                "{} has the part `{refused}`",
                route.path
            );
        }
    }
    for closed in [
        "/api/v3/auth/sessions",
        "/api/v3/admin/host/requests",
        "/api/v3/admin/events/stream",
        "/api/v3/admin/access/accounts/{id}/sessions",
    ] {
        assert!(!may(closed, closed), "{closed}");
    }
}

/// The build-lesson administrator routes accept no widget or agent-browser credential.
#[test]
fn lesson_routes_are_administrator_only() {
    for path in [
        "/api/v3/admin/lessons",
        "/api/v3/admin/lessons/candidates",
        "/api/v3/admin/lessons/flags/{id}/decide",
    ] {
        let route = ROUTES
            .iter()
            .find(|route| route.path == path)
            .unwrap_or_else(|| panic!("{path} is missing from the credential route table"));
        assert!(
            route.widget.is_empty()
                && route.page.is_empty()
                && !route.agent_browser
                && !route.public,
            "{path} must stay administrator-only"
        );
    }
}

/// The widget list keeps to the chat: no family that is never for widgets can slip in.
#[test]
fn the_widget_allowlist_stays_inside_the_chat() {
    let allowed: Vec<_> = ROUTES
        .iter()
        .filter(|route| !route.widget.is_empty())
        .collect();
    // 59: sign-out, which ends only the credential it is called with (website pass, plan accepted 2026-12-28). Before it
    // 58: the browser in the chat for signed-in people (user decision 2026-12-31). Before it 51: unarchive follows archive for widget visitors (Action::Archive). Before it 50: links,
    // people and the answer to the agent's request for help, as in the app. Before them
    // 42: Report an issue follows the member level too (the same decision). Before it 41: the chat actions a level may hold (user decision 2026-12-23), checked per level in
    // embed::website_action. Before that 34: a person answers their own "Send this issue report?" card in the widget too.
    assert_eq!(
        allowed.len(),
        59,
        "a change to the widget allowlist needs a decision"
    );
    for route in allowed {
        let path = route.path;
        assert!(
            path.starts_with("/api/v3/sessions")
                || path.starts_with("/api/v3/runs/")
                || path.starts_with("/api/v3/approvals/")
                || path == "/api/v3/user/status"
                || path == "/api/v3/agents/{id}/access-summary"
                || path == "/api/v3/wiki/articles/{slug}"
                || path.starts_with("/api/v3/browser/page/")
                // Decided 2026-12-11: a widget visitor has their own Main Chat with the bound
                // agent (embed::scope_request refuses any other agent).
                || path == "/api/v3/models/agents/{id}/main-chat/open"
                || path == "/api/v3/models/agents/{id}/main-notes"
                || path == "/api/v3/embed/{id}/sign-out",
            "{path}"
        );
        for refused in [
            "admin",
            "administrator",
            "settings",
            "abilities",
            "build-tasks",
            "builds",
            "background-tasks",
            "messaging-routes",
            "page-preview",
            "feedback",
            "file-manager",
            "host",
            "storage",
            "promotions",
            "source-review",
            "state-inspect",
            "context-remedy",
        ] {
            assert!(
                !path.split('/').any(|part| part == refused),
                "{path} has the segment `{refused}`"
            );
        }
    }
    assert!(!widget_may(&Method::POST, Some("/api/v3/feedback")));
    assert!(!widget_may(&Method::GET, None));
    // Sharing: exactly these, for the widget alone.
    for (path, methods) in [
        ("/api/v3/sessions/{sid}/help/answer", "POST"),
        ("/api/v3/sessions/{sid}/invitations", "POST"),
        ("/api/v3/sessions/{sid}/invitations/{id}", "DELETE"),
        ("/api/v3/sessions/{sid}/invitations/{id}/link", "POST"),
        ("/api/v3/sessions/{sid}/people-invite", "PUT"),
        ("/api/v3/sessions/{sid}/people-messages", "GET POST"),
        ("/api/v3/sessions/{sid}/people-messages/read", "POST"),
        ("/api/v3/sessions/{sid}/people/{user}", "DELETE"),
    ] {
        let route = ROUTES.iter().find(|route| route.path == path).unwrap();
        assert_eq!(route.widget, methods, "{path}");
        assert!(!route.agent_browser && route.page.is_empty(), "{path}");
    }
    // Nobody comes into somebody else's chat through a widget, or sees which ones staff may join.
    for path in [
        "/api/v3/chat-invitations/redeem",
        "/api/v3/sessions/{sid}/join",
        "/api/v3/staff-requests",
        "/api/v3/notifications/counts",
        "/api/v3/notifications/agents",
        "/api/v3/notifications/agents/later",
        "/api/v3/notifications/agents/read",
        "/api/v3/notifications/choices",
        "/api/v3/notifications/fresh",
        "/api/v3/team-announcements/{number}",
        "/api/v3/team-messages",
        "/api/v3/team-messages/{id}",
        "/api/v3/agents/{id}/shared-sessions",
        "/api/v3/sessions/{sid}/queued/{message_id}",
    ] {
        let route = ROUTES.iter().find(|route| route.path == path).unwrap();
        assert!(route.widget.is_empty(), "{path}");
    }
    assert!(widget_may(&Method::HEAD, Some("/api/v3/sessions")));
    assert!(widget_may(&Method::PATCH, Some("/api/v3/sessions/{id}")));
    assert!(widget_may(
        &Method::POST,
        Some("/api/v3/sessions/{id}/unarchive")
    ));
    assert!(!widget_may(&Method::DELETE, Some("/api/v3/sessions/{id}")));
    assert!(!widget_may(
        &Method::POST,
        Some("/api/v3/models/agents/{id}/main-notes")
    ));
    // The Chat options panel may change the conversation's mode and model, never read the
    // mode route itself (it reads them from controls) or change the agent's own model.
    assert!(widget_may(&Method::PUT, Some("/api/v3/sessions/{id}/mode")));
    assert!(widget_may(
        &Method::PUT,
        Some("/api/v3/sessions/{id}/model")
    ));
    assert!(!widget_may(
        &Method::GET,
        Some("/api/v3/sessions/{id}/mode")
    ));
    assert!(!widget_may(&Method::PUT, Some("/api/v3/agents/{id}/model")));
}

/// The page behind an outside agent's link has exactly these routes (docs/outside-agents.md):
/// one more is a decision, not a side effect.
#[test]
fn a_handover_page_has_exactly_the_routes_of_its_chat() {
    let listed: BTreeSet<(&str, &str)> = ROUTES
        .iter()
        .flat_map(|route| {
            route
                .page
                .split_whitespace()
                .map(|method| (route.path, method))
        })
        .collect();
    let session = |rest: &str| format!("/api/v3/sessions/{{id}}{rest}");
    let expected: BTreeSet<(String, &str)> = [
        (session(""), "GET"),
        (session("/events"), "GET"),
        (session("/controls"), "GET"),
        (session("/background"), "GET"),
        (session("/usage"), "GET"),
        (session("/messages"), "POST"),
        (session("/stop"), "POST"),
        (session("/visit"), "POST"),
        (session("/attachments"), "POST"),
        (session("/attachments/{aid}"), "GET"),
        (session("/attachments/{aid}/content"), "GET"),
        (session("/components/{cid}/answer"), "POST"),
        (session("/components/{cid}/dismiss"), "POST"),
        ("/api/v3/runs/{id}/{action}".into(), "POST"),
        ("/api/v3/approvals/{id}/decision".into(), "POST"),
        ("/api/v3/core/vault/{sid}/{name}".into(), "POST"),
        ("/api/v3/core/vault/{sid}/{name}".into(), "DELETE"),
        ("/api/v3/outside-agents/chats/{sid}/continue".into(), "POST"),
        ("/api/v3/outside-agents/chats/{sid}/icon".into(), "GET"),
        ("/api/v3/git-hosts/grants".into(), "POST"),
        ("/api/v3/git-hosts/grants/dismiss".into(), "POST"),
        ("/api/v3/git-hosts/grants/{id}".into(), "DELETE"),
    ]
    .into();
    let listed: BTreeSet<(String, &str)> = listed
        .into_iter()
        .map(|(path, method)| (path.to_owned(), method))
        .collect();
    assert_eq!(listed, expected);
    let registered = registered();
    for (path, method) in &listed {
        let (methods, signed) = &registered[path];
        assert!(*signed && methods.contains(method), "{method} {path}");
    }
    assert!(!page_may(&Method::PATCH, Some("/api/v3/sessions/{id}")));
    assert!(!page_may(&Method::GET, Some("/api/v3/git-hosts/grants")));
    assert!(!page_may(&Method::GET, None));
}

/// Agent browsers never read administrator routes or stored sign-ins and credentials.
#[test]
fn agent_browsers_do_not_read_credentials_or_administrator_routes() {
    for route in ROUTES.iter().filter(|route| route.agent_browser) {
        let path = route.path;
        assert!(
            !path.starts_with("/admin/")
                && !path.starts_with("/api/v3/admin/")
                && !path.contains("/administrator/")
                && !path.contains("credential")
                && !path.ends_with("/embed"),
            "{path}"
        );
    }
    for path in [
        "/api/v3/auth/sessions",
        "/api/v3/browser/sites",
        "/api/v3/browser/devices",
        "/api/v3/core/webhooks/{id}/setup",
        "/api/v3/status",
    ] {
        assert!(!agent_browser_may_read(Some(path)), "{path}");
    }
    assert!(agent_browser_may_read(Some("/api/v3/sessions/{id}")));
    assert!(!agent_browser_may_read(None));
}

/// The generated route guard list (`route_guard_table.rs`, checked against the live router by
/// `route_guard_tests`) names exactly the routes this table marks signed-in. A new signed-in
/// route whose list was not regenerated, or a route that left the signed-in layer, fails here.
#[test]
fn route_guard_list_matches_signed_in_routes() {
    let signed_in: BTreeSet<&str> = ROUTES
        .iter()
        .filter(|route| !route.public)
        .map(|route| route.path)
        .collect();
    let listed: BTreeSet<&str> = super::super::route_guard_table::GUARDED
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'))
        .filter_map(|line| line.split_once(' ').map(|(_, path)| path.trim()))
        .collect();
    let unlisted: Vec<_> = signed_in.difference(&listed).collect();
    let extra: Vec<_> = listed.difference(&signed_in).collect();
    assert!(
        unlisted.is_empty() && extra.is_empty(),
        "regenerate src/api/route_guard_table.rs: signed-in routes not in it {unlisted:?}; \
         listed routes not signed-in here {extra:?}"
    );
}
