//! Rules tests: paths, envelopes, credential shape, account choice, snippet insertion,
//! globs and diffs. No network or Cloudflare account is involved.

use super::*;
use serde_json::json;

#[test]
fn account_and_project_paths_refuse_anything_else() {
    let account = "0123456789abcdef0123456789abcdef";
    assert!(valid_account(account));
    assert!(!valid_account("short"));
    assert!(!valid_account("0123456789abcdef0123456789abcde/"));
    assert_eq!(
        pages_projects_path(account).expect("valid"),
        format!("/accounts/{account}/pages/projects")
    );
    assert_eq!(
        pages_deployments_path(account, "my-site").expect("valid"),
        format!("/accounts/{account}/pages/projects/my-site/deployments")
    );
    assert!(pages_project_path(account, "../etc").is_err());
    assert!(pages_project_path(account, "Upper").is_err());
    assert!(valid_project("a-b9"));
    assert!(!valid_project("-a"));
    assert!(pages_project_path("nope", "a").is_err());
}

#[test]
fn query_values_are_encoded() {
    assert_eq!(query(&[]), "");
    assert_eq!(query(&[("per_page", "10")]), "?per_page=10");
    assert_eq!(
        query(&[("name", "example.com"), ("type", "A")]),
        "?name=example.com&type=A"
    );
    assert_eq!(encode_component("a b/c"), "a%20b%2Fc");
}

#[test]
fn global_keys_are_recognized_and_scoped_tokens_are_not() {
    assert!(global_key_shaped(&"a".repeat(37)));
    assert!(global_key_shaped("0123456789abcdef0123456789abcdef01234"));
    assert!(!global_key_shaped(
        "abcdefghijklmnopqrstuvwxyz0123456789ABCD"
    ));
    assert!(!global_key_shaped("short"));
}

#[test]
fn envelopes_return_results_and_redact_failures() {
    let value = "redaction-fixture-value";
    let ok = envelope(br#"{"success":true,"result":[{"id":"a"}]}"#, value).expect("success");
    assert_eq!(ok, json!([{"id":"a"}]));
    let failure = envelope(
        br#"{"success":false,"errors":[{"code":10000,"message":"bad token redaction-fixture-value"}]}"#,
        value,
    )
    .expect_err("refused");
    assert_eq!(failure.code, 10000);
    assert_eq!(failure.message, "bad token [redacted]");
    assert!(envelope(b"not json", value).is_err());
    assert_eq!(redact("ok", ""), "ok");
    assert_eq!(
        redact(&"x".repeat(600), "").chars().count(),
        MAX_ERROR_CHARS + 1
    );
}

#[test]
fn accounts_are_listed_and_chosen() {
    let result = json!([
        {"id":"0123456789abcdef0123456789abcdef","name":"Main"},
        {"id":"fedcba9876543210fedcba9876543210","name":"Other"}
    ]);
    let accounts = read_accounts(&result);
    assert_eq!(accounts.len(), 2);
    assert_eq!(
        choose_account(&accounts, Some("Other")).expect("named").id,
        "fedcba9876543210fedcba9876543210"
    );
    assert_eq!(
        choose_account(&accounts, Some("fedcba9876543210fedcba9876543210"))
            .expect("id")
            .name,
        "Other"
    );
    let missing = choose_account(&accounts, None).expect_err("ambiguous");
    assert!(format!("{missing}").contains("Main") && format!("{missing}").contains("Other"));
    let unknown = choose_account(&accounts, Some("Nope")).expect_err("unknown");
    assert!(format!("{unknown}").contains("Nope"));
    let only = read_accounts(&json!([{"id":"a","name":"Solo"}]));
    assert_eq!(choose_account(&only, None).expect("only").name, "Solo");
    assert!(choose_account(&[], None).is_err());
}

#[test]
fn placements_parse_and_reject_bad_markers() {
    assert_eq!(placement(None).expect("default"), Placement::BodyEnd);
    assert_eq!(
        placement(Some("head_end")).expect("head"),
        Placement::HeadEnd
    );
    assert_eq!(
        placement(Some("marker:widget-1")).expect("marker"),
        Placement::Marker("widget-1".into())
    );
    assert!(placement(Some("marker: Upper")).is_err());
    assert!(placement(Some("elsewhere")).is_err());
}

#[test]
fn snippets_are_idempotent_and_placements_work() {
    let page = "<html>\n<head>\n<title>x</title>\n</head>\n<body>\n<p>hi</p>\n</body>\n</html>\n";
    let widget = "<script src=\"https://widget.example/embed.js\"></script>";

    let body = insert_snippet(page, widget, &Placement::BodyEnd)
        .expect("valid")
        .expect("changed");
    assert!(body.contains(&format!("{widget}\n</body>")));
    assert_eq!(
        insert_snippet(&body, widget, &Placement::BodyEnd).expect("valid"),
        None
    );

    let head = insert_snippet(page, widget, &Placement::HeadEnd)
        .expect("valid")
        .expect("changed");
    assert!(head.contains(&format!("{widget}\n</head>")));

    let marked = insert_snippet(page, widget, &Placement::Marker("hero".into()))
        .expect("valid")
        .expect("changed");
    assert!(marked.contains("<!-- webagent:hero -->"));
    let replaced = insert_snippet(&marked, "<b>new</b>", &Placement::Marker("hero".into()))
        .expect("valid")
        .expect("changed");
    assert!(replaced.contains("<!-- webagent:hero -->\n<b>new</b>\n<!-- /webagent:hero -->"));
    assert!(!replaced.contains(widget));

    let fragment = "<p>only</p>";
    let appended = insert_snippet(fragment, widget, &Placement::BodyEnd)
        .expect("valid")
        .expect("changed");
    assert!(appended.ends_with(&format!("{widget}\n")));

    assert!(insert_snippet("<html></html>", widget, &Placement::HeadEnd).is_err());
    assert!(insert_snippet(page, "  ", &Placement::BodyEnd).is_err());

    let one_marker = format!("<!-- webagent:hero -->\n{}\n", widget);
    assert!(insert_snippet(&one_marker, "<b>y</b>", &Placement::Marker("hero".into())).is_err());
}

#[test]
fn globs_stay_in_a_folder_unless_doubled() {
    assert!(glob_match("*.html", "index.html"));
    assert!(!glob_match("*.html", "docs/index.html"));
    assert!(glob_match("**/*.html", "index.html"));
    assert!(glob_match("**/*.html", "docs/a/index.html"));
    assert!(glob_match("docs/**", "docs/a/index.html"));
    assert!(glob_match("a?c.txt", "abc.txt"));
    assert!(!glob_match("a?c.txt", "a/c.txt"));
    assert!(!glob_match("*.css", "index.html"));
}

#[test]
fn unified_diff_shows_the_changed_region() {
    let before = "a\nb\nc\n";
    let after = "a\nb\nc\nd\n";
    let diff = unified_diff("site/index.html", before, after);
    assert!(diff.starts_with("--- a/site/index.html\n+++ b/site/index.html\n"));
    assert!(diff.contains("\n+d\n"));
    assert!(!diff.contains("-a"));
    let added = unified_diff("site/new.html", "", "hello\n");
    assert!(added.contains("@@ -0,0 +1,1 @@"));
    assert!(added.contains("+hello"));
}
