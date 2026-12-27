//! The product's name for text the server writes, from the released `brand/brand.json`
//! (docs/branding.md). Read on every call, so a rename applies without a rebuild or a restart.
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// What the product is called while no released file could be read yet.
const UNNAMED: &str = "App";

/// The last name read, kept for a moment when the released folder is being replaced.
static LAST: Mutex<Option<String>> = Mutex::new(None);

/// The released `brand/` folder, beside the released `web/`.
fn folder() -> PathBuf {
    std::env::var_os("V3_WEB_ROOT").map_or_else(
        || crate::paths::app().join("assets/current/v3/brand"),
        |web| PathBuf::from(web).with_file_name("brand"),
    )
}

/// The name in `folder`, by the same rule as `brand/render.mjs`: 1 to 30 letters, digits,
/// spaces, dots or hyphens, so it is safe unescaped in mail headers, links and pages.
fn read(folder: &Path) -> Option<String> {
    let brand = crate::read(&folder.join("brand.json")).ok()?;
    let name = brand["name"].as_str()?;
    let allowed = |c: char| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-');
    let edge = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    ((1..=30).contains(&name.chars().count())
        && name.chars().all(allowed)
        && edge(name.chars().next())
        && edge(name.chars().next_back()))
    .then(|| name.to_owned())
}

/// The product's name as people see it.
#[must_use]
pub fn name() -> String {
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(name) = read(&folder()) {
        *last = Some(name);
    }
    last.clone().unwrap_or_else(|| UNNAMED.to_owned())
}

#[cfg(test)]
mod tests {
    use super::read;

    #[test]
    fn the_name_comes_from_the_released_file_and_a_bad_one_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(read(folder.path()), None);
        for (name, accepted) in [
            ("Newname", true),
            ("New-name 2.0", true),
            ("", false),
            (" Newname", false),
            ("Newname-", false),
            ("New\r\nBcc: x", false),
            ("<b>Newname", false),
            ("a name that is far longer than thirty characters", false),
        ] {
            let text = serde_json::json!({ "name": name }).to_string();
            std::fs::write(folder.path().join("brand.json"), text).unwrap();
            let expected = accepted.then(|| name.to_owned());
            assert_eq!(read(folder.path()), expected, "{name:?}");
        }
    }
}
