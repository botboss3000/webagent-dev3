//! The product's name and web addresses for the server, from the released `brand/brand.json`
//! (docs/branding.md). Read on every call, so a rename applies without a rebuild.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

/// The last value read for each key, kept for a moment when the released folder is being replaced.
static LAST: Mutex<BTreeMap<&'static str, String>> = Mutex::new(BTreeMap::new());

/// The released `brand/` folder, beside the released `web/`.
fn folder() -> PathBuf {
    std::env::var_os("V3_WEB_ROOT").map_or_else(
        || crate::paths::app().join("assets/current/v3/brand"),
        |web| PathBuf::from(web).with_file_name("brand"),
    )
}

/// The value of `key` in `folder` when it is `valid`.
fn read(folder: &Path, key: &str, valid: fn(&str) -> bool) -> Option<String> {
    let brand = crate::read(&folder.join("brand.json")).ok()?;
    let value = brand[key].as_str()?;
    valid(value).then(|| value.to_owned())
}

/// The released value of `key`, else the last one read, else `unknown`.
fn value(key: &'static str, valid: fn(&str) -> bool, unknown: &str) -> String {
    let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(value) = read(&folder(), key, valid) {
        last.insert(key, value);
    }
    last.get(key)
        .map_or_else(|| unknown.to_owned(), Clone::clone)
}

/// The rule of `brand/render.mjs`: 1 to 30 letters, digits, spaces, dots or hyphens, so a name
/// is safe unescaped in mail headers, links and pages.
fn is_name(name: &str) -> bool {
    let allowed = |c: char| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-');
    let edge = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    (1..=30).contains(&name.chars().count())
        && name.chars().all(allowed)
        && edge(name.chars().next())
        && edge(name.chars().next_back())
}

/// An https address of plain characters that does not end in a slash.
fn is_link(link: &str) -> bool {
    link.strip_prefix("https://").is_some_and(|rest| {
        rest.starts_with(|c: char| c.is_ascii_alphanumeric())
            && !rest.ends_with('/')
            && rest
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '/'))
    })
}

/// An address that is only a scheme and a host.
fn is_origin(link: &str) -> bool {
    is_link(link) && link.matches('/').count() == 2
}

/// The product's name as people see it.
#[must_use]
pub fn name() -> String {
    value("name", is_name, "App")
}

/// Where the product's source code is published.
#[must_use]
pub fn source() -> String {
    value("source", is_link, "https://app.invalid")
}

/// This installation's address without a trailing slash: `V3_PUBLIC_ORIGIN`, else the
/// product's own app address.
#[must_use]
pub fn public_origin() -> String {
    std::env::var("V3_PUBLIC_ORIGIN").map_or_else(
        |_| value("app", is_origin, "https://app.invalid"),
        |origin| origin.trim_end_matches('/').to_owned(),
    )
}

/// How the server names itself to websites and providers it calls: the name's plain letters
/// and digits, and the product's website.
#[must_use]
pub fn user_agent() -> String {
    agent(&name(), &value("site", is_origin, "https://app.invalid"))
}

fn agent(name: &str, site: &str) -> String {
    let mut token: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
    if token.is_empty() {
        token.push_str("App");
    }
    format!("{token}-v3/1.0 (+{site})")
}

#[cfg(test)]
mod tests {
    use super::{agent, is_link, is_name, is_origin, read};

    #[test]
    fn the_name_comes_from_the_released_file_and_a_bad_one_is_refused() {
        let folder = tempfile::tempdir().unwrap();
        assert_eq!(read(folder.path(), "name", is_name), None);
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
            assert_eq!(read(folder.path(), "name", is_name), expected, "{name:?}");
        }
    }

    #[test]
    fn addresses_are_plain_https_ones() {
        for (link, origin, any) in [
            ("https://example.com", true, true),
            ("https://example.com/", false, false),
            ("https://example.com/owner/code", false, true),
            ("http://example.com", false, false),
            ("https:///example.com", false, false),
            ("https://example.com\r\nx: y", false, false),
            ("https://me@example.com", false, false),
        ] {
            assert_eq!((is_origin(link), is_link(link)), (origin, any), "{link:?}");
        }
    }

    #[test]
    fn the_user_agent_fits_a_header_whatever_the_name() {
        let site = "https://example.com";
        assert_eq!(
            agent("Newname", site),
            "Newname-v3/1.0 (+https://example.com)"
        );
        assert_eq!(agent("Née 2.0", site), "Ne20-v3/1.0 (+https://example.com)");
        assert_eq!(agent("名", site), "App-v3/1.0 (+https://example.com)");
    }
}
