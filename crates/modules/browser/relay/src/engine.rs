//! The browser engine's own files (tinybrowser, MIT, and its fonts, OFL). They are too large for
//! the source tree, so the server fetches the pinned version once from a public copy of the npm
//! registry, checks each file's fingerprint and keeps it, packed, in the state folder. The
//! JavaScript half of the same version is `web/vendor/tinybrowser/`: change both together.
use crate::{admitted_with, on_website, person, refused, Caller};
use axum::body::Body;
use axum::extract::{Extension, Path};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use sha2::{Digest, Sha256};
use std::path::{Path as FilePath, PathBuf};
use std::time::Duration;
use webagent_host_core::ApiError;

const SOURCE: &str = "https://cdn.jsdelivr.net/npm/";
const FETCH: Duration = Duration::from_secs(180);

struct File {
    name: &'static str,
    /// The package, its version and the file in it.
    from: &'static str,
    size: usize,
    sha256: &'static str,
}

const FILES: [File; 8] = [
    File {
        name: "tinybrowser.core.wasm",
        from: "@tinybrowser/wasm@0.0.28/dist/wasm/tinybrowser.core.wasm",
        size: 17_648_285,
        sha256: "598a2be387c5e8968281ec730517fcf3f3a766fc5da03c679faa4c67603ffb32",
    },
    File {
        name: "tinybrowser.core2.wasm",
        from: "@tinybrowser/wasm@0.0.28/dist/wasm/tinybrowser.core2.wasm",
        size: 904,
        sha256: "834fcc61c7ede807a7c9dd662cde92e830b0329414bc475060e46e25b56079a7",
    },
    File {
        name: "tinybrowser.core3.wasm",
        from: "@tinybrowser/wasm@0.0.28/dist/wasm/tinybrowser.core3.wasm",
        size: 678,
        sha256: "a9b9a3c242fc22e42cdcf2e95bc5705d7e66460773b21429dfdbf929f8444df0",
    },
    File {
        name: "inter.woff2",
        from: "@fontsource-variable/inter@6.0.1/files/inter-latin-wght-normal.woff2",
        size: 49_084,
        sha256: "547e20084dd8c790810ed9d511253308763e1843eaf701fcb2119e6f317074fc",
    },
    File {
        name: "inter-ext.woff2",
        from: "@fontsource-variable/inter@6.0.1/files/inter-latin-ext-wght-normal.woff2",
        size: 81_768,
        sha256: "94a98d06adb9dec204fdd3e93b5f4358959297d6757c6643a48b780ee71ffe4b",
    },
    File {
        name: "inter-cyrillic.woff2",
        from: "@fontsource-variable/inter@6.0.1/files/inter-cyrillic-wght-normal.woff2",
        size: 18_084,
        sha256: "0d5174e53fd0f68a521bda9803aaf8a0ad223f3093c2c7a7fc3c9e261b2f47e9",
    },
    File {
        name: "inter-greek.woff2",
        from: "@fontsource-variable/inter@6.0.1/files/inter-greek-wght-normal.woff2",
        size: 18_308,
        sha256: "82e58a8dd5ed367f44a68d569ca5b1dbf8829881a6f2caf945961eedd59213c1",
    },
    File {
        name: "symbols.woff2",
        from: "@fontsource/noto-sans-symbols-2@6.0.0/files/noto-sans-symbols-2-symbols-400-normal.woff2",
        size: 376_740,
        sha256: "533f9d252231c8c6ce2d8ad4a6288bdce030d37fff764d9ca9bcc623787a5299",
    },
];

fn mime(name: &str) -> &'static str {
    if name.ends_with(".wasm") {
        "application/wasm"
    } else {
        "font/woff2"
    }
}

/// Where the packed copy of `file` is kept. The fingerprint is its name, so another version is
/// another file.
fn kept(root: &FilePath, file: &File) -> PathBuf {
    root.join("browser-engine")
        .join(format!("{}.gz", file.sha256))
}

/// Checks `bytes` against the pinned fingerprint, packs them and puts them in place whole.
fn keep(target: &FilePath, bytes: &[u8], sha256: &str) -> anyhow::Result<()> {
    use std::io::Write as _;
    let found: String = Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    anyhow::ensure!(found == sha256, "the file is not the pinned one");
    let folder = target
        .parent()
        .ok_or_else(|| anyhow::anyhow!("no folder"))?;
    std::fs::create_dir_all(folder)?;
    let part = target.with_extension("part");
    let mut packer =
        flate2::write::GzEncoder::new(std::fs::File::create(&part)?, flate2::Compression::best());
    packer.write_all(bytes)?;
    packer.finish()?.sync_all()?;
    std::fs::rename(&part, target)?;
    Ok(())
}

/// The packed copy of `file`, fetched first when this server does not have it yet.
async fn ready(root: &FilePath, file: &'static File) -> anyhow::Result<PathBuf> {
    // One fetch at a time: everybody else waits for it and then finds the file.
    static FETCHING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let target = kept(root, file);
    if tokio::fs::try_exists(&target).await? {
        return Ok(target);
    }
    let _one = FETCHING.lock().await;
    if tokio::fs::try_exists(&target).await? {
        return Ok(target);
    }
    let url = format!("{SOURCE}{}", file.from).parse()?;
    let answer = webagent_web_egress::get(&url, HeaderMap::new(), FETCH, file.size + 1).await?;
    anyhow::ensure!(answer.status == 200, "answered {}", answer.status);
    let to = target.clone();
    tokio::task::spawn_blocking(move || keep(&to, &answer.body, file.sha256)).await??;
    Ok(target)
}

/// One engine file. It is public code, the same for everyone, so any person signed in to the app
/// gets it; on a website only who has the browser there.
pub(crate) async fn file(
    Extension(app): Caller,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let caller = person(&app)?;
    if on_website(caller) {
        let agent = caller.agent_id.as_deref().ok_or_else(refused)?;
        admitted_with(&app, agent).await?;
    }
    let Some(file) = FILES.iter().find(|file| file.name == name) else {
        return Ok(StatusCode::NOT_FOUND.into_response());
    };
    let tag = format!("\"{}\"", file.sha256);
    let known = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.contains(file.sha256));
    if known {
        return Ok((StatusCode::NOT_MODIFIED, [(header::ETAG, tag)]).into_response());
    }
    let opened = async {
        let path = ready(&app.store.root, file).await?;
        let opened = tokio::fs::File::open(path).await?;
        let length = opened.metadata().await?.len();
        anyhow::Ok((opened, length))
    };
    let (opened, length) = opened.await.map_err(|error| {
        eprintln!("browser engine file {} unavailable: {error}", file.name);
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "This server could not get the browser. Try again in a few minutes.".into(),
        )
    })?;
    Ok((
        [
            (header::CONTENT_TYPE, mime(file.name).to_owned()),
            (header::CONTENT_ENCODING, "gzip".to_owned()),
            (header::CONTENT_LENGTH, length.to_string()),
            (header::ETAG, tag),
        ],
        Body::from_stream(tokio_util::io::ReaderStream::new(opened)),
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use std::io::Read as _;

    #[test]
    fn only_the_pinned_file_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("browser-engine/x.gz");
        // The fingerprint of "abc".
        let good = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(keep(&target, b"abd", good).is_err());
        assert!(!target.exists());
        keep(&target, b"abc", good).unwrap();
        let mut text = String::new();
        flate2::read::GzDecoder::new(std::fs::File::open(&target).unwrap())
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "abc");
    }

    #[test]
    fn every_file_is_pinned() {
        for file in &FILES {
            assert_eq!(file.sha256.len(), 64, "{}", file.name);
            let version = file.from.rsplit_once('@').map(|(_, rest)| rest);
            assert!(version.is_some_and(|text| text.starts_with(|c: char| c.is_ascii_digit())));
            assert!(format!("{SOURCE}{}", file.from)
                .parse::<reqwest::Url>()
                .is_ok());
        }
    }
}
