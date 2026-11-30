//! Workers rules tests: names, content types, templates, `worker.json` validation, upload
//! metadata and multipart downloads. No network or Cloudflare account is involved.

use super::*;
use serde_json::json;

#[test]
fn names_and_content_types_are_checked() {
    assert!(valid_script_name("my-worker_1"));
    assert!(!valid_script_name("my worker"));
    assert!(!valid_script_name(""));
    assert!(valid_module_name("index.js"));
    assert!(!valid_module_name("../index.js"));
    assert!(!valid_module_name(".hidden"));
    assert_eq!(
        module_content_type("index.js"),
        "application/javascript+module"
    );
    assert_eq!(module_content_type("mod.wasm"), "application/wasm");
    assert_eq!(module_content_type("notes.txt"), "text/plain");
    assert_eq!(module_content_type("blob.bin"), "application/octet-stream");
}

#[test]
fn templates_start_with_a_main_module() {
    for name in ["hello", "json-api", "static-redirect", "kv-cache"] {
        let template = template(name).expect("template");
        assert!(template
            .files
            .iter()
            .any(|(file, _)| *file == template.main));
        assert!(template.files[0].1.contains("export default"));
    }
    assert!(template("missing").is_none());
}

#[test]
fn worker_config_reads_and_builds_metadata() {
    let config = Config::read(
        br#"{
            "main": "index.js",
            "compatibility_date": "2025-01-01",
            "compatibility_flags": ["nodejs_compat"],
            "bindings": [
                {"type": "kv_namespace", "name": "CACHE", "namespace_id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
                {"type": "d1", "name": "DB", "id": "b"},
                {"type": "secret_text", "name": "TOKEN"},
                {"type": "plain_text", "name": "MODE", "text": "prod"}
            ],
            "notes": "ignored"
        }"#,
    )
    .expect("valid worker.json");
    assert_eq!(config.main, "index.js");
    assert_eq!(config.compatibility_flags, vec!["nodejs_compat"]);
    assert_eq!(config.secrets(), vec!["TOKEN"]);
    let metadata = config.metadata();
    assert_eq!(metadata["main_module"], "index.js");
    assert_eq!(metadata["compatibility_date"], "2025-01-01");
    assert_eq!(metadata["bindings"].as_array().expect("bindings").len(), 3);
    assert!(!metadata.to_string().contains("secret_text"));
    assert!(!metadata.to_string().contains("TOKEN"));
}

#[test]
fn worker_config_refuses_incomplete_bindings() {
    for bad in [
        br#"{"main":"index.js","bindings":[{"type":"kv_namespace","name":"CACHE"}]}"#.as_slice(),
        br#"{"main":"index.js","bindings":[{"type":"plain_text","name":"MODE"}]}"#.as_slice(),
        br#"{"main":"index.js","bindings":[{"type":"mystery","name":"X"}]}"#.as_slice(),
        br#"{"main":"index.js","bindings":[{"type":"ai","name":"9bad"}]}"#.as_slice(),
        br#"{"main":"../index.js"}"#.as_slice(),
        br#"{"main":"index.js","compatibility_date":"soon"}"#.as_slice(),
        br#"{}"#.as_slice(),
    ] {
        assert!(
            Config::read(bad).is_err(),
            "{}",
            String::from_utf8_lossy(bad)
        );
    }
    assert!(Config::read(br#"{"main":"index.js","bindings":[{"type":"ai","name":"AI"}]}"#).is_ok());
}

type PartSpec<'a> = (&'a str, Option<&'a str>, Option<&'a str>, &'a [u8]);

fn body(boundary: &str, parts: &[PartSpec<'_>]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, filename, content_type, bytes) in parts {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        match filename {
            Some(filename) => body.extend_from_slice(
                format!(
                    "Content-Disposition: form-data; name=\"{name}\"; filename=\"{filename}\"\r\n"
                )
                .as_bytes(),
            ),
            None => body.extend_from_slice(
                format!("Content-Disposition: form-data; name=\"{name}\"\r\n").as_bytes(),
            ),
        }
        if let Some(content_type) = content_type {
            body.extend_from_slice(format!("Content-Type: {content_type}\r\n").as_bytes());
        }
        body.extend_from_slice(b"\r\n");
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

#[test]
fn multipart_downloads_are_read() {
    let raw = body(
        "BOUNDARY",
        &[
            (
                "index.js",
                Some("index.js"),
                Some("application/javascript+module"),
                b"export default { fetch() { return new Response('x'); } };\n",
            ),
            ("extra.txt", Some("extra.txt"), Some("text/plain"), b"hi"),
        ],
    );
    let parts = parse_multipart("multipart/form-data; boundary=BOUNDARY", &raw).expect("multipart");
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].name, "index.js");
    assert_eq!(parts[0].filename.as_deref(), Some("index.js"));
    assert_eq!(
        parts[0].content_type.as_deref(),
        Some("application/javascript+module")
    );
    assert!(parts[0].bytes.ends_with(b"};\n"));
    assert_eq!(parts[1].bytes, b"hi");
    let quoted = parse_multipart("multipart/form-data; boundary=\"BOUNDARY\"", &raw)
        .expect("quoted boundary");
    assert_eq!(quoted.len(), 2);
}

#[test]
fn multipart_refusals_are_plain() {
    assert!(parse_multipart("text/plain", b"x").is_err());
    assert!(parse_multipart("multipart/form-data; boundary=B", b"--B\r\nbroken").is_err());
    let no_name = b"--B\r\nContent-Type: text/plain\r\n\r\nx\r\n--B--\r\n";
    assert!(parse_multipart("multipart/form-data; boundary=B", no_name).is_err());
}

#[test]
fn metadata_keeps_plain_bindings_and_omits_secret_values() {
    let config = Config {
        main: "index.js".into(),
        compatibility_date: None,
        compatibility_flags: Vec::new(),
        bindings: vec![
            json!({"type":"plain_text","name":"MODE","text":"prod"}),
            json!({"type":"secret_text","name":"API_KEY"}),
        ],
    };
    let metadata = config.metadata();
    assert_eq!(metadata["bindings"].as_array().expect("bindings").len(), 1);
    assert_eq!(metadata["bindings"][0]["name"], "MODE");
}
