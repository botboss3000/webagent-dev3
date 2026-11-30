//! Zone and storage rules: DNS record names, KV keys, R2 bucket names, queue names and the
//! D1 statement classifier that keeps a read call read-only.

use anyhow::{bail, Result};

/// The record types this ability creates or updates.
pub const DNS_TYPES: [&str; 12] = [
    "A", "AAAA", "CNAME", "MX", "TXT", "SRV", "NS", "CAA", "PTR", "SPF", "DNSKEY", "DS",
];

/// A supported DNS record type, in either case.
#[must_use]
pub fn valid_record_type(record_type: &str) -> bool {
    DNS_TYPES
        .iter()
        .any(|known| known.eq_ignore_ascii_case(record_type))
}

/// The canonical uppercase form of a supported record type.
#[must_use]
pub fn record_type(record_type: &str) -> Option<String> {
    DNS_TYPES
        .iter()
        .find(|known| known.eq_ignore_ascii_case(record_type))
        .map(|known| (*known).to_owned())
}

/// A DNS record name: `@` for the apex, `*` for a wildcard, or a hostname below the zone.
#[must_use]
pub fn valid_record_name(name: &str) -> bool {
    let name = name.trim();
    !name.is_empty()
        && name.len() <= 253
        && !name.ends_with('.')
        && name.split('.').all(|label| {
            label == "@"
                || label == "*"
                || (!label.is_empty()
                    && label.len() <= 63
                    && label
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
                    && !label.starts_with('-')
                    && !label.ends_with('-'))
        })
}

/// A KV key: 1 to 512 bytes without control characters.
#[must_use]
pub fn valid_kv_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 512 && !key.chars().any(|character| character.is_control())
}

/// An R2 bucket name: 3 to 63 lowercase letters, digits and hyphens, starting and ending
/// with one of the first two.
#[must_use]
pub fn valid_bucket(name: &str) -> bool {
    (3..=63).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
}

/// A queue name: 1 to 63 letters, digits, `_` and `-`.
#[must_use]
pub fn valid_queue_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// Refuse `sql` unless it is a single read-only statement (SELECT, WITH ... SELECT, a read
/// PRAGMA, or EXPLAIN). String literals and comments are stripped first, so words inside
/// them never decide the answer.
///
/// # Errors
/// When the statement is a write, a read PRAGMA written with `=`, or more than one statement.
pub fn read_only_sql(sql: &str) -> Result<()> {
    let code = code_only(sql);
    let first = code
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned();
    if !matches!(first.as_str(), "select" | "with" | "pragma" | "explain") {
        bail!("Only SELECT, WITH ... SELECT, a read PRAGMA or EXPLAIN may run here; use cf_d1_execute for a write");
    }
    if first == "pragma" && code.contains('=') {
        bail!("A PRAGMA with = changes the database; use cf_d1_execute");
    }
    for keyword in [
        "insert", "update", "delete", "replace", "create", "drop", "alter", "attach", "detach",
        "vacuum", "reindex", "truncate",
    ] {
        if code
            .split(|character: char| !character.is_ascii_alphanumeric() && character != '_')
            .any(|word| word == keyword)
        {
            bail!("Only a read statement may run here; use cf_d1_execute for a write");
        }
    }
    let trimmed = code.trim_end();
    if trimmed.trim_end_matches(';').contains(';') {
        bail!("One statement per call");
    }
    Ok(())
}

/// The statement with comments and quoted text replaced by spaces, lowercased.
fn code_only(sql: &str) -> String {
    let mut code = String::with_capacity(sql.len());
    let mut chars = sql.chars().peekable();
    while let Some(character) = chars.next() {
        match character {
            '-' if chars.peek() == Some(&'-') => {
                for character in chars.by_ref() {
                    if character == '\n' {
                        break;
                    }
                }
                code.push(' ');
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = '\0';
                for character in chars.by_ref() {
                    if previous == '*' && character == '/' {
                        break;
                    }
                    previous = character;
                }
                code.push(' ');
            }
            '\'' | '"' | '`' => {
                let quote = character;
                let mut previous = '\0';
                for character in chars.by_ref() {
                    if character == quote && previous != '\\' {
                        break;
                    }
                    previous = character;
                }
                code.push(' ');
            }
            other => code.push(other.to_ascii_lowercase()),
        }
    }
    code
}

#[cfg(test)]
mod tests;
