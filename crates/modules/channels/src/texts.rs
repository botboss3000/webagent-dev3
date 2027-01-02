//! The fixed texts the messaging app shows, one file per language in `texts/`. Every status
//! line starts with a mark, so it is never taken for the agent's own words. No native speaker
//! has checked the translations yet (plan, 11.10). An owner's own welcome text wins over these.
use serde_json::{Map, Value};
use std::sync::OnceLock;

/// The languages, with their file. English first: it is used for anything unknown.
const FILES: [(&str, &str); 10] = [
    ("en", include_str!("../texts/en.json")),
    ("es", include_str!("../texts/es.json")),
    ("pt", include_str!("../texts/pt.json")),
    ("fr", include_str!("../texts/fr.json")),
    ("de", include_str!("../texts/de.json")),
    ("it", include_str!("../texts/it.json")),
    ("ar", include_str!("../texts/ar.json")),
    ("hi", include_str!("../texts/hi.json")),
    ("zh", include_str!("../texts/zh.json")),
    ("ru", include_str!("../texts/ru.json")),
];

fn tables() -> &'static Vec<(&'static str, Map<String, Value>)> {
    static TABLES: OnceLock<Vec<(&'static str, Map<String, Value>)>> = OnceLock::new();
    TABLES.get_or_init(|| {
        FILES
            .iter()
            .map(|(code, file)| {
                let table = serde_json::from_str::<Value>(file)
                    .ok()
                    .and_then(|value| value.as_object().cloned())
                    .unwrap_or_default();
                (*code, table)
            })
            .collect()
    })
}

/// The language code for a tag such as `pt-br` or `ZH_hans`; English when none fits.
#[must_use]
pub fn language(tag: Option<&str>) -> &'static str {
    let Some(tag) = tag else {
        return "en";
    };
    let base = tag
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    FILES
        .iter()
        .map(|(code, _)| *code)
        .find(|code| *code == base)
        .unwrap_or("en")
}

/// Whether `code` names one of the languages.
#[must_use]
pub fn known(code: &str) -> bool {
    FILES.iter().any(|(known, _)| *known == code)
}

/// Text `key` in `code`, with each `{name}` of `fill` put in. English when the language lacks
/// it; the key itself when English lacks it too (a test keeps that from happening).
#[must_use]
pub fn text(code: &str, key: &str, fill: &[(&str, &str)]) -> String {
    let find = |code: &str| {
        tables()
            .iter()
            .find(|(known, _)| *known == code)
            .and_then(|(_, table)| table.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let mut out = find(code)
        .or_else(|| find("en"))
        .unwrap_or_else(|| key.to_owned());
    for (name, value) in fill {
        out = out.replace(&format!("{{{name}}}"), value);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_every_text_with_the_same_places() {
        let english = &tables()[0].1;
        assert!(english.len() >= 25);
        for (code, table) in tables() {
            assert_eq!(table.len(), english.len(), "{code}");
            for (key, value) in english {
                let theirs = table[key].as_str().unwrap();
                for place in ["{chat}", "{working}", "{link}", "{list}"] {
                    assert_eq!(
                        value.as_str().unwrap().contains(place),
                        theirs.contains(place),
                        "{code} {key} {place}"
                    );
                }
                let marked = ["yes", "no"].contains(&key.as_str()) || theirs.starts_with("ℹ️");
                assert!(marked, "{code} {key} has no mark");
            }
        }
    }

    #[test]
    fn languages_come_from_tags_and_fall_back_to_english() {
        assert_eq!(language(Some("pt-br")), "pt");
        assert_eq!(language(Some("ZH_hans")), "zh");
        assert_eq!(language(Some("nl")), "en");
        assert_eq!(language(None), "en");
        assert!(known("ru") && !known("nl"));
        assert_eq!(
            text("de", "new_chat", &[("chat", "Reise")]),
            "ℹ️ Neuer Chat: Reise"
        );
        assert_eq!(text("xx", "stopped", &[]), "ℹ️ Stopped.");
    }
}
