//! The `?v=` stamps the running release gave its own page files (build-service/README.md, "Web
//! cache stamps"). Only a file asked for under one of them may be kept without asking again: a
//! live preview's copy has stamps of its own, and a tab left open after a preview ended still asks
//! under those, while it gets the release's files.
use crate::pages::release_web_root;
use std::{
    collections::HashSet,
    path::Path,
    sync::{Arc, Mutex},
};

/// The release pages whose files carry a stamp each; every module import carries the version.
const PAGES: [&str; 2] = ["index.html", "embed/embed.html"];
const LENGTH: usize = 12;

/// The stamps of the release last read, under its version.
static READ: Mutex<Option<(String, Arc<HashSet<String>>)>> = Mutex::new(None);

/// The non-empty `v=` value of a UI file's query.
#[must_use]
pub fn value(query: Option<&str>) -> Option<&str> {
    query?
        .split('&')
        .filter_map(|pair| pair.strip_prefix("v="))
        .find(|stamp| !stamp.is_empty())
}

/// Whether the release now served gave the stamp `stamp` itself.
pub async fn given(stamp: &str) -> bool {
    given_in(&release_web_root(), stamp).await
}

async fn given_in(web: &Path, stamp: &str) -> bool {
    // The version changes with any page file, so it says whether the stamps read are still true.
    let Some(version) = tokio::fs::read_to_string(web.join("shell/version.js"))
        .await
        .ok()
        .and_then(|text| version(&text))
    else {
        return false;
    };
    let kept = READ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
        .filter(|(of, _)| *of == version);
    let stamps = if let Some((_, stamps)) = kept {
        stamps
    } else {
        let mut stamps = HashSet::from([version.clone()]);
        for page in PAGES {
            if let Ok(text) = tokio::fs::read_to_string(web.join(page)).await {
                stamps.extend(page_stamps(&text));
            }
        }
        let stamps = Arc::new(stamps);
        *READ
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((version, stamps.clone()));
        stamps
    };
    stamps.contains(stamp)
}

fn is_stamp(text: &str) -> bool {
    text.len() == LENGTH && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// `WEB_ASSET_VERSION` of a release; `None` in source, where it is a placeholder.
fn version(text: &str) -> Option<String> {
    let value = text.split_once("WEB_ASSET_VERSION = '")?.1;
    let value = value.split_once('\'')?.0;
    is_stamp(value).then(|| value.to_owned())
}

fn page_stamps(html: &str) -> impl Iterator<Item = String> + '_ {
    html.split("?v=")
        .skip(1)
        .filter_map(|rest| rest.get(..LENGTH))
        .filter(|stamp| is_stamp(stamp))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stamp_is_the_v_of_the_query() {
        assert_eq!(value(Some("v=a1")), Some("a1"));
        assert_eq!(value(Some("x=1&v=a1")), Some("a1"));
        for none in [None, Some("v="), Some("version=1"), Some("xv=1")] {
            assert_eq!(value(none), None);
        }
    }

    #[tokio::test]
    async fn only_the_stamps_of_the_served_release_count() -> std::io::Result<()> {
        let folder = tempfile::tempdir()?;
        let web = folder.path();
        std::fs::create_dir_all(web.join("shell"))?;
        std::fs::create_dir_all(web.join("embed"))?;
        let release = |version: &str, page: &str| {
            std::fs::write(
                web.join("shell/version.js"),
                format!("export const WEB_ASSET_VERSION = '{version}';\n"),
            )?;
            std::fs::write(
                web.join("index.html"),
                format!("<script src=\"/web/shell/shell.js?v={page}\"></script>"),
            )
        };
        std::fs::write(web.join("embed/embed.html"), "/web/e.css?v=eeeeeeeeeeee")?;
        release("aaaaaaaaaaaa", "111111111111")?;
        for own in ["aaaaaaaaaaaa", "111111111111", "eeeeeeeeeeee"] {
            assert!(given_in(web, own).await, "{own}");
        }
        // A preview's copy, or the release before.
        assert!(!given_in(web, "bbbbbbbbbbbb").await);
        release("bbbbbbbbbbbb", "222222222222")?;
        assert!(given_in(web, "bbbbbbbbbbbb").await);
        assert!(!given_in(web, "aaaaaaaaaaaa").await);
        assert!(!given_in(web, "111111111111").await);
        // Unstamped source keeps nothing.
        release("dev", "dev")?;
        assert!(!given_in(web, "dev").await);
        Ok(())
    }
}
