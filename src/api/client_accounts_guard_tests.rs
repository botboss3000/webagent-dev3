//! Guard: who somebody is must be asked of their own group of accounts (docs/account-databases.md,
//! "Groups for clients"). Code that reads the app's own accounts directly finds no client person,
//! and an access repository without the groups refuses them. Both are right in some places, so a
//! new one has to be looked at and named here.
use std::path::{Path, PathBuf};

/// Files that use the app's own accounts directly (`accounts_repository()`). Before adding one:
/// for what anybody may be or do, use `AccountsStore::account_by_id`, `listed_account` or
/// `account_exists`, which look in every group.
const OWN_ACCOUNTS_ONLY: &[&str] = &[
    "crates/app-runs/src/lib.rs",
    "crates/modules/access/app/src/account_authentication.rs",
    "crates/modules/access/app/src/account_management.rs",
    "crates/modules/access/app/src/guest_archive.rs",
    "crates/modules/access/app/src/guest_rules.rs",
    "crates/modules/access/app/src/owner_dashboard.rs",
    "crates/modules/access/app/src/registration.rs",
    "crates/modules/access/app/src/unreadable_accounts.rs",
    "crates/modules/access/app/src/website_return.rs",
    "crates/modules/access/host/repository.rs",
    "crates/modules/access/host-storage/src/accounts.rs",
    "crates/modules/accounts/host/src/lib.rs",
    "crates/modules/administration/host/api/host_admin.rs",
    "crates/modules/agents/host/api.rs",
    "crates/modules/agents/host-storage/src/lib.rs",
    "crates/modules/browser/host/browser.rs",
    "crates/modules/chat/access/src/lib.rs",
    "crates/modules/chat/host/api/shared_chat.rs",
    "crates/modules/chat/host-storage/src/help_alerts.rs",
    "crates/modules/chat/host-storage/src/shared_chat.rs",
    "crates/modules/engine/host/services.rs",
    "crates/modules/notifications/host/api.rs",
    "crates/modules/notifications/host/callbacks.rs",
    "crates/modules/notifications/host/mail.rs",
    "crates/modules/notifications/messages/src/announcements.rs",
    "crates/modules/notifications/messages/src/fixtures.rs",
    "crates/modules/notifications/push/src/routes.rs",
    "crates/modules/notifications/push/src/sender.rs",
    "crates/modules/outside_agents/host/src/consent.rs",
    "crates/modules/outside_agents/host/src/tokens.rs",
    "crates/modules/outside_agents/host/src/visitor.rs",
    "crates/modules/storage/host/src/account_levels.rs",
    "crates/modules/storage/host/src/scan.rs",
    "crates/modules/webapp/host/ui_pages.rs",
    "crates/store-host/src/history_retention.rs",
    "src/accounts.rs",
    "src/api/accounts/guest_retention.rs",
    "src/api/auth.rs",
    "src/api/chat.rs",
    "src/api/embed.rs",
    "src/api/model_usage.rs",
    "src/api/optional_auth.rs",
];

/// Files that build an access repository without `with_groups`.
const WITHOUT_GROUPS: &[(&str, &str)] = &[(
    "crates/modules/storage/host/src/account_levels.rs",
    "reads only the access policy file",
)];

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let (path, name) = (entry.path(), entry.file_name());
        if path.is_dir() {
            if name != "target" && !name.to_string_lossy().ends_with("tests") {
                sources(&path, out);
            }
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            if !stem.ends_with("tests") && !stem.ends_with("_test") {
                out.push(path);
            }
        }
    }
}

/// Access repositories built in `text` whose next call is not `with_groups`.
fn built_without_groups(text: &str) -> usize {
    let code: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    [
        "access::storage::Repository::new(",
        "AccessRepository::new(",
    ]
    .iter()
    .flat_map(|name| code.split(name).skip(1))
    .filter(|after| {
        let mut open = 1;
        let end = after.find(|c| {
            open += i32::from(c == '(') - i32::from(c == ')');
            open == 0
        });
        !end.is_some_and(|end| after[end + 1..].starts_with(".with_groups("))
    })
    .count()
}

#[test]
fn accounts_are_asked_of_their_own_group() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    for dir in ["src", "crates"] {
        sources(&root.join(dir), &mut files);
    }
    assert!(files.len() > 500, "too few files: {}", files.len());
    let (mut own, mut without) = (Vec::new(), Vec::new());
    for file in files {
        let relative = file.strip_prefix(root).unwrap().to_string_lossy();
        let text = std::fs::read_to_string(&file).unwrap();
        if text.contains("accounts_repository()") && !OWN_ACCOUNTS_ONLY.contains(&&*relative) {
            own.push(relative.to_string());
        }
        let known = WITHOUT_GROUPS.iter().any(|(path, _)| *path == relative);
        if built_without_groups(&text) > 0 && !known {
            without.push(relative.to_string());
        }
    }
    assert!(
        own.is_empty(),
        "These files ask only the app's own accounts, where a client's people are not. Use \
         AccountsStore::account_by_id, listed_account or account_exists, or add the file to \
         OWN_ACCOUNTS_ONLY: {own:?}"
    );
    assert!(
        without.is_empty(),
        "These files build an access repository that refuses a client's people. Add .with_groups(..) \
         right after new(..), or the file with its reason to WITHOUT_GROUPS: {without:?}"
    );
}

#[test]
fn the_scan_sees_a_repository_without_the_groups() {
    let with = "AccessRepository::new(a, &f(b),\n c)\n  .with_groups(C::open_group)";
    assert_eq!(built_without_groups(with), 0);
    let without = "webagent_access::storage::Repository::new(a, &f(b)).live_access(u)";
    assert_eq!(built_without_groups(without), 1);
}
