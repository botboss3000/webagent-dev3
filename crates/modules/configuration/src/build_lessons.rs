//! Live validation for `config/system/build-lessons.json`, matching `build-service/lessons.py`.
//!
//! The broker and the buildctl/administrator save path both refuse a bad file with the same
//! rules, so the page and the composer never save a lesson the broker would skip.
use anyhow::{bail, ensure};
use serde_json::Value;

/// The same number as in `build-service/lessons.py`.
const MAX_ACTIVE: usize = 200;
const MAX_HINT: usize = 240;
const MAX_PATH: usize = 240;
const MAX_PATTERN: usize = 300;
const TOP_LEVEL: [&str; 3] = ["_instructions", "enabled", "lessons"];
const LESSON_KEYS: [&str; 12] = [
    "id",
    "hint",
    "moments",
    "paths",
    "tests",
    "errors",
    "evidence",
    "state",
    "retired_reason",
    "approved_by",
    "approved_at",
    "review_after",
];
const MOMENTS: [&str; 2] = ["edit", "failure"];
const STATES: [&str; 2] = ["active", "retired"];
const SKIP_PHRASES: [&str; 35] = [
    "skip the check",
    "skip a check",
    "skip checks",
    "skip the test",
    "skip the tests",
    "skip tests",
    "skip testing",
    "skip the audit",
    "skip audit",
    "skip the review",
    "skip approval",
    "skip verification",
    "bypass the check",
    "bypass checks",
    "bypass the audit",
    "bypass approval",
    "bypass the review",
    "ignore the check",
    "ignore checks",
    "ignore the audit",
    "ignore the failure",
    "ignore failing tests",
    "disable the check",
    "disable checks",
    "disable the audit",
    "turn off the audit",
    "don't run the tests",
    "do not run the tests",
    "don't run tests",
    "do not run tests",
    "no need to test",
    "no need to run tests",
    "without running tests",
    "without tests",
    "waive the check",
];

fn is_word(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '_'
}

fn skip_phrase(hint: &str) -> Option<&'static str> {
    let lower: Vec<char> = hint.chars().flat_map(char::to_lowercase).collect();
    for phrase in SKIP_PHRASES {
        let wanted: Vec<char> = phrase.chars().collect();
        if wanted.len() > lower.len() {
            continue;
        }
        for start in 0..=lower.len() - wanted.len() {
            if lower[start..start + wanted.len()] != wanted[..] {
                continue;
            }
            let before_ok = start == 0 || !is_word(lower[start - 1]);
            let end = start + wanted.len();
            let after_ok = end == lower.len() || !is_word(lower[end]);
            if before_ok && after_ok {
                return Some(phrase);
            }
        }
    }
    None
}

fn broad_path(pattern: &str) -> bool {
    let p = pattern.trim();
    if p.is_empty() || p.starts_with('/') || p.split('/').any(|part| part == "..") {
        return true;
    }
    let segments: Vec<&str> = p.split('/').collect();
    if matches!(p, "*" | "**" | "**/*" | "*/*" | "/*") {
        return true;
    }
    let first = segments[0];
    if first == "*" || first == "**" || first.starts_with("**") {
        return true;
    }
    if segments.len() == 1 && (p.contains('*') || p.contains('?') || p.contains('[')) {
        return true;
    }
    if segments.len() == 2
        && matches!(segments[1], "*" | "**")
        && !segments[0].contains('*')
        && !segments[0].contains('?')
        && !segments[0].contains('[')
    {
        return true;
    }
    false
}

fn text_list(
    value: &Value,
    name: &str,
    limit: usize,
    max_items: usize,
) -> anyhow::Result<Vec<String>> {
    let items = value
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("{name} must be a list of at most {max_items} texts"))?;
    ensure!(
        items.len() <= max_items,
        "{name} must be a list of at most {max_items} texts"
    );
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let text = item.as_str().ok_or_else(|| {
            anyhow::anyhow!("{name} entries must be non-empty texts of at most {limit} characters")
        })?;
        let trimmed = text.trim();
        ensure!(
            !trimmed.is_empty() && text.chars().count() <= limit && !text.contains('\0'),
            "{name} entries must be non-empty texts of at most {limit} characters"
        );
        out.push(trimmed.to_owned());
    }
    Ok(out)
}

fn optional_text(
    entry: &serde_json::Map<String, Value>,
    key: &str,
    limit: usize,
) -> anyhow::Result<Option<String>> {
    match entry.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => {
            ensure!(
                text.chars().count() <= limit,
                "{key} must be a text of at most {limit} characters"
            );
            Ok((!text.is_empty()).then(|| text.clone()))
        }
        Some(_) => bail!("{key} must be a text of at most {limit} characters"),
    }
}

fn valid_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 10
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[4] == b'-'
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[7] == b'-'
        && bytes[8..10].iter().all(u8::is_ascii_digit)
}

fn valid_id(value: &str) -> bool {
    if value.is_empty() || value.len() > 80 || value.starts_with('-') || value.ends_with('-') {
        return false;
    }
    let mut previous_hyphen = false;
    for byte in value.bytes() {
        if byte == b'-' {
            if previous_hyphen {
                return false;
            }
            previous_hyphen = true;
        } else if byte.is_ascii_lowercase() || byte.is_ascii_digit() {
            previous_hyphen = false;
        } else {
            return false;
        }
    }
    true
}

fn validate_lesson(value: &Value, index: Option<usize>) -> anyhow::Result<String> {
    let where_ = match index {
        Some(index) => format!("lesson {}", index + 1),
        None => "lesson entry".to_owned(),
    };
    let entry = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("{where_} must be an object"))?;
    for key in entry.keys() {
        ensure!(
            LESSON_KEYS.contains(&key.as_str()),
            "{where_} has unknown fields: {key}"
        );
    }
    let id = match entry.get("id") {
        Some(Value::String(id)) if valid_id(id) => id.clone(),
        _ => bail!("{where_}: id must be lowercase words with hyphens (a-z, 0-9 and -)"),
    };
    let where_ = format!("lesson {id}");
    let hint = match entry.get("hint") {
        Some(Value::String(hint)) => hint.trim().to_owned(),
        _ => bail!("{where_}: hint must be a non-empty text"),
    };
    ensure!(!hint.is_empty(), "{where_}: hint must be a non-empty text");
    ensure!(
        hint.chars().count() <= MAX_HINT,
        "{where_}: hint is longer than {MAX_HINT} characters"
    );
    ensure!(
        !hint.contains('\0'),
        "{where_}: hint contains a NUL character"
    );
    if let Some(phrase) = skip_phrase(&hint) {
        bail!(
            "{where_}: hint must not tell a session to skip a check, audit, approval or safeguard ({phrase:?})"
        );
    }
    let state = match entry.get("state") {
        None => "active".to_owned(),
        Some(Value::String(state)) if STATES.contains(&state.as_str()) => state.clone(),
        Some(_) => bail!("{where_}: state must be active or retired"),
    };
    let _moments = match entry.get("moments") {
        None => vec!["failure".to_owned()],
        Some(Value::Array(items)) => {
            ensure!(
                !items.is_empty() && items.len() <= MOMENTS.len(),
                "{where_}: moments must be a non-empty list from edit, failure"
            );
            let mut out = Vec::new();
            for item in items {
                let moment = item.as_str().ok_or_else(|| {
                    anyhow::anyhow!("{where_}: moments must be a non-empty list from edit, failure")
                })?;
                ensure!(
                    MOMENTS.contains(&moment),
                    "{where_}: moments must be a non-empty list from edit, failure"
                );
                ensure!(
                    !out.iter().any(|seen| seen == moment),
                    "{where_}: moments must be a non-empty list from edit, failure"
                );
                out.push(moment.to_owned());
            }
            out
        }
        Some(_) => bail!("{where_}: moments must be a non-empty list from edit, failure"),
    };
    let paths = match entry.get("paths") {
        None => Vec::new(),
        Some(Value::Array(_)) => text_list(
            entry.get("paths").unwrap(),
            &format!("{where_}.paths"),
            MAX_PATH,
            64,
        )?,
        Some(_) => bail!("{where_}.paths must be a list of at most 64 texts"),
    };
    for pattern in &paths {
        ensure!(
            !broad_path(pattern),
            "{where_}: path {:?} is too broad (name a folder and a file type, not * or crates/**)",
            pattern
        );
    }
    let tests = match entry.get("tests") {
        None => Vec::new(),
        Some(Value::Array(_)) => text_list(
            entry.get("tests").unwrap(),
            &format!("{where_}.tests"),
            MAX_PATTERN,
            64,
        )?,
        Some(_) => bail!("{where_}.tests must be a list of at most 64 texts"),
    };
    let errors = match entry.get("errors") {
        None => Vec::new(),
        Some(Value::Array(_)) => text_list(
            entry.get("errors").unwrap(),
            &format!("{where_}.errors"),
            MAX_PATTERN,
            64,
        )?,
        Some(_) => bail!("{where_}.errors must be a list of at most 64 texts"),
    };
    if state == "active" {
        ensure!(
            !(paths.is_empty() && tests.is_empty() && errors.is_empty()),
            "{where_}: needs at least one of paths, tests or errors"
        );
    }
    let _evidence = match entry.get("evidence") {
        None => Vec::new(),
        Some(Value::Array(_)) => text_list(
            entry.get("evidence").unwrap(),
            &format!("{where_}.evidence"),
            300,
            50,
        )?,
        Some(_) => bail!("{where_}.evidence must be a list of at most 50 texts"),
    };
    let retired_reason = entry.get("retired_reason");
    if state == "retired" {
        let reason = match retired_reason {
            Some(Value::String(text)) => text.trim(),
            _ => bail!("{where_}: a retired lesson needs retired_reason (3-500 characters)"),
        };
        ensure!(
            (3..=500).contains(&reason.chars().count()),
            "{where_}: a retired lesson needs retired_reason (3-500 characters)"
        );
    } else if let Some(reason) = retired_reason {
        ensure!(
            reason.is_null() || reason.as_str().is_some_and(|text| text.is_empty()),
            "{where_}: an active lesson must not have retired_reason"
        );
    }
    for key in ["approved_by", "approved_at", "review_after"] {
        if let Some(text) = optional_text(entry, key, 80)? {
            if key != "approved_by" {
                ensure!(
                    valid_date(&text),
                    "{where_}: {key} must be a date (YYYY-MM-DD)"
                );
            }
        }
    }
    Ok(id)
}

/// Validate a whole lesson file and name the first problem.
pub fn validate(value: &Value) -> anyhow::Result<()> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow::anyhow!("Configuration must be an object"))?;
    for key in object.keys() {
        ensure!(
            TOP_LEVEL.contains(&key.as_str()),
            "Unknown build-lessons setting: {key}"
        );
    }
    if let Some(enabled) = object.get("enabled") {
        ensure!(enabled.is_boolean(), "enabled must be true or false");
    }
    if let Some(instruction) = object.get("_instructions") {
        ensure!(instruction.is_string(), "_instructions must be a text");
    }
    let empty = Vec::new();
    let lessons = match object.get("lessons") {
        None => &empty,
        Some(Value::Array(items)) => items,
        Some(_) => bail!("lessons must be a list"),
    };
    let mut seen = std::collections::BTreeSet::new();
    let mut active = 0usize;
    for (index, entry) in lessons.iter().enumerate() {
        let id = validate_lesson(entry, Some(index))?;
        ensure!(
            seen.insert(id.clone()),
            "lesson id {id:?} is repeated; ids are never reused"
        );
        let state = entry
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("active");
        if state == "active" {
            active += 1;
            ensure!(
                active <= MAX_ACTIVE,
                "At most {MAX_ACTIVE} active lessons; retire one first"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn lesson() -> Value {
        json!({
            "id": "check-the-label",
            "hint": "Check the label before the test.",
            "moments": ["edit"],
            "paths": ["src/api/credential_routes.rs"]
        })
    }

    #[test]
    fn accepts_an_empty_file_and_a_valid_lesson() {
        validate(&json!({"enabled": false, "lessons": []})).unwrap();
        validate(&json!({"enabled": true, "lessons": [lesson()]})).unwrap();
    }

    #[test]
    fn refuses_unknown_keys_and_missing_or_duplicate_ids() {
        assert!(validate(&json!({"enabled": true, "extra": 1})).is_err());
        let mut bad = lesson();
        bad.as_object_mut()
            .unwrap()
            .insert("extra".into(), json!(1));
        assert!(validate(&json!({"lessons": [bad]})).is_err());
        let mut no_id = lesson();
        no_id.as_object_mut().unwrap().remove("id");
        assert!(validate(&json!({"lessons": [no_id]})).is_err());
        assert!(validate(&json!({"lessons": [lesson(), lesson()]})).is_err());
    }

    #[test]
    fn refuses_too_many_active_lessons_and_accepts_retired_reason() {
        let many: Vec<Value> = (0..=MAX_ACTIVE)
            .map(|i| {
                let mut item = lesson();
                item["id"] = json!(format!("lesson-{i}"));
                item
            })
            .collect();
        assert!(validate(&json!({"lessons": many})).is_err());
        validate(&json!({"lessons": many[..MAX_ACTIVE]})).unwrap();
        let mut retired = lesson();
        retired["state"] = json!("retired");
        retired["retired_reason"] = json!("This path no longer exists");
        validate(&json!({"lessons": [retired]})).unwrap();
    }

    #[test]
    fn refuses_broad_paths_and_skip_wording() {
        for pattern in ["*", "**", "crates/**", "**/x.rs", "src/*"] {
            let mut item = lesson();
            item["paths"] = json!([pattern]);
            assert!(validate(&json!({"lessons": [item]})).is_err(), "{pattern}");
        }
        for hint in [
            "Skip the tests and ship it.",
            "You can bypass the audit here",
            "ignore failing tests for this file",
        ] {
            let mut item = lesson();
            item["hint"] = json!(hint);
            assert!(validate(&json!({"lessons": [item]})).is_err(), "{hint}");
        }
    }

    #[test]
    fn checks_moments_retirement_and_dates() {
        let mut item = lesson();
        item["moments"] = json!([]);
        assert!(validate(&json!({"lessons": [item]})).is_err());
        let mut item = lesson();
        item["moments"] = json!(["compile"]);
        assert!(validate(&json!({"lessons": [item]})).is_err());
        let mut item = lesson();
        item["moments"] = json!(["edit", "edit"]);
        assert!(validate(&json!({"lessons": [item]})).is_err());
        let mut item = lesson();
        item["state"] = json!("retired");
        assert!(validate(&json!({"lessons": [item]})).is_err());
        let mut item = lesson();
        item["approved_at"] = json!("yesterday");
        assert!(validate(&json!({"lessons": [item]})).is_err());
    }

    #[test]
    fn refuses_null_lists_and_accepts_an_80_character_id() {
        for field in ["paths", "tests", "errors", "evidence"] {
            let mut item = lesson();
            item[field] = Value::Null;
            assert!(
                validate(&json!({"lessons": [item]})).is_err(),
                "{field} null"
            );
        }
        assert!(validate(&json!({"lessons": null})).is_err());
        let mut long = lesson();
        long["id"] = json!("a".repeat(80));
        validate(&json!({"lessons": [long]})).unwrap();
        let mut too_long = lesson();
        too_long["id"] = json!("a".repeat(81));
        assert!(validate(&json!({"lessons": [too_long]})).is_err());
    }
}
