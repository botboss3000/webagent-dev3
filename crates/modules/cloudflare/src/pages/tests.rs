//! Pages rules tests: asset keys, content types, deployable paths, the manifest and its
//! diff, and the multipart form. No network or Cloudflare account is involved.

use super::*;

fn asset(path: &str, bytes: &[u8]) -> Asset {
    Asset {
        path: path.to_owned(),
        key: asset_key(bytes, path),
        bytes: bytes.to_vec(),
    }
}

#[test]
fn asset_keys_pin_the_wrangler_input_shape() {
    // SHA-256(base64(content) + extension), first 32 hex characters.
    assert_eq!(
        asset_key(b"hello\n", "index.html"),
        "8124ff1ec2b13cf42a3f42a029efa373"
    );
    assert_eq!(
        asset_key(b"foobar", "logo.png"),
        "bcd13f56f3e26c13563fcf399512fd5b"
    );
    assert_eq!(
        asset_key(b"", "empty.css"),
        "36e64f19f57a05c8cd5b6bf7eff72703"
    );
    assert_eq!(extension("index.html"), "html");
    assert_eq!(extension("a/b.JS"), "JS");
    assert_eq!(extension("noext"), "");
    assert_eq!(extension(".gitignore"), "");
}

#[test]
fn content_types_cover_the_common_site_files() {
    assert_eq!(content_type("index.html"), "text/html; charset=utf-8");
    assert_eq!(content_type("app.js"), "text/javascript; charset=utf-8");
    assert_eq!(content_type("style.CSS"), "text/css; charset=utf-8");
    assert_eq!(content_type("font.woff2"), "font/woff2");
    assert_eq!(content_type("blob.bin"), "application/octet-stream");
}

#[test]
fn deployable_paths_skip_dotfiles_and_node_modules() {
    assert!(deployable("index.html"));
    assert!(deployable("docs/a/b.css"));
    assert!(!deployable(".cf-manifest.json"));
    assert!(!deployable("docs/.hidden"));
    assert!(!deployable("node_modules/pkg/index.js"));
    assert!(!deployable("a//b"));
    assert!(!deployable("../escape"));
}

#[test]
fn manifest_round_trips_and_reports_staleness() {
    let manifest = Manifest {
        version: MANIFEST_VERSION,
        project: "site".into(),
        account_id: "a".repeat(32),
        deployment_id: "d1".into(),
        deployment_url: "https://site.pages.dev".into(),
        branch: "main".into(),
        created_at: 1,
        files: BTreeMap::from([(
            "index.html".into(),
            FileEntry {
                hash: "abc".into(),
                bytes: 6,
            },
        )]),
    };
    let bytes = manifest.to_bytes().expect("serializes");
    assert_eq!(Manifest::read(&bytes).expect("reads"), manifest);
    assert!(!manifest.stale("d1"));
    assert!(manifest.stale("d2"));
    assert!(Manifest::read(br#"{"version":9}"#).is_err());
    assert!(Manifest::read(b"not json").is_err());
}

#[test]
fn diff_names_added_changed_and_removed_files() {
    let first = asset("index.html", b"one");
    let manifest = Manifest {
        version: MANIFEST_VERSION,
        project: "site".into(),
        account_id: "a".repeat(32),
        deployment_id: "d1".into(),
        deployment_url: String::new(),
        branch: "main".into(),
        created_at: 0,
        files: BTreeMap::from([
            (
                "index.html".into(),
                FileEntry {
                    hash: first.key.clone(),
                    bytes: 3,
                },
            ),
            (
                "old.css".into(),
                FileEntry {
                    hash: "x".into(),
                    bytes: 1,
                },
            ),
        ]),
    };
    let assets = vec![
        first,
        asset("index.html", b"two"),
        asset("new.js", b"three"),
    ];
    let changes = diff(Some(&manifest), &assets);
    assert_eq!(changes.unchanged, 1);
    assert_eq!(changes.changed, vec!["index.html".to_owned()]);
    assert_eq!(changes.added, vec!["new.js".to_owned()]);
    assert_eq!(changes.removed, vec!["old.css".to_owned()]);
    let summary = changes.summary(10);
    assert!(summary.contains("added 1"));
    assert!(summary.contains("unchanged 1"));
    let empty = diff(None, &assets);
    assert_eq!(empty.added.len(), 3);
}

#[test]
fn multipart_uses_crlf_boundaries_and_named_parts() {
    let body = multipart(
        "BOUNDARY",
        &[
            ("manifest", "{\"/index.html\":\"abc\"}"),
            ("branch", "main"),
        ],
        &[
            FormFile {
                name: "_headers",
                filename: Some("_headers"),
                content_type: Some("text/plain"),
                bytes: b"/*\n  X-Test: 1\n",
            },
            FormFile {
                name: "_worker.js",
                filename: Some("_worker.js"),
                content_type: Some("text/javascript"),
                bytes: b"export default {};\n",
            },
        ],
    );
    let text = String::from_utf8(body).expect("utf-8");
    assert!(text.starts_with("--BOUNDARY\r\n"));
    assert!(text.ends_with("--BOUNDARY--\r\n"));
    assert!(text.contains(
        "Content-Disposition: form-data; name=\"manifest\"\r\n\r\n{\"/index.html\":\"abc\"}\r\n"
    ));
    assert!(text.contains(
        "Content-Disposition: form-data; name=\"_headers\"; filename=\"_headers\"\r\nContent-Type: text/plain\r\n\r\n/*\n  X-Test: 1\n\r\n"
    ));
}
