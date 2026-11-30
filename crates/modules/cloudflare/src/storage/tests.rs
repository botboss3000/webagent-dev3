//! Zone and storage rules tests: DNS names and types, KV/R2/queue names, and the D1
//! read-only classifier.

use super::*;

#[test]
fn dns_types_and_names_are_checked() {
    assert!(valid_record_type("a"));
    assert!(valid_record_type("CNAME"));
    assert!(!valid_record_type("SOA"));
    assert_eq!(record_type("mx").as_deref(), Some("MX"));
    assert!(record_name_ok("@"));
    assert!(record_name_ok("www"));
    assert!(record_name_ok("*.example.com"));
    assert!(record_name_ok("_dmarc.example.com"));
    assert!(!record_name_ok(""));
    assert!(!record_name_ok("bad name"));
    assert!(!record_name_ok("example.com."));
    assert!(!record_name_ok("-bad.example.com"));
}

fn record_name_ok(name: &str) -> bool {
    valid_record_name(name)
}

#[test]
fn storage_names_are_checked() {
    assert!(valid_kv_key("session:1"));
    assert!(!valid_kv_key(""));
    assert!(valid_bucket("my-bucket"));
    assert!(!valid_bucket("My_Bucket"));
    assert!(!valid_bucket("-bad"));
    assert!(valid_queue_name("jobs_1"));
    assert!(!valid_queue_name("bad queue"));
}

#[test]
fn read_statements_pass_the_d1_classifier() {
    for sql in [
        "SELECT * FROM users",
        "select count(*) from users where id = ?",
        "  SELECT 1;",
        "WITH recent AS (SELECT * FROM users) SELECT * FROM recent",
        "PRAGMA table_info(users)",
        "EXPLAIN SELECT * FROM users",
        "SELECT 'delete from users' AS note",
        "-- drop everything\nSELECT 1",
        "/* insert */ SELECT 2",
        "SELECT 1 -- trailing; comment",
    ] {
        assert!(read_only_sql(sql).is_ok(), "{sql}");
    }
}

#[test]
fn write_statements_are_refused_by_the_d1_classifier() {
    for sql in [
        "INSERT INTO users (name) VALUES ('x')",
        "update users set name = 'x'",
        "DELETE FROM users",
        "DROP TABLE users",
        "CREATE TABLE t (id INTEGER)",
        "ALTER TABLE users ADD COLUMN x",
        "PRAGMA journal_mode = WAL",
        "WITH x AS (SELECT 1) DELETE FROM users",
        "SELECT 1; DELETE FROM users",
        "SELECT 1; SELECT 2",
        "ATTACH DATABASE 'x' AS y",
        "",
    ] {
        assert!(read_only_sql(sql).is_err(), "{sql}");
    }
}
