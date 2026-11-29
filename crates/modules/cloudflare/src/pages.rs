//! Pages deploy mechanics that can be tested without a Cloudflare account: the asset key,
//! the local `.cf-manifest.json`, the diff against it, and the multipart deployment form.
//!
//! The key uses the same input shape as wrangler (`base64(content)` plus the extension,
//! first 32 hex characters) but SHA-256 instead of BLAKE3, because BLAKE3 is not in the
//! offline build cache. The asset store only needs a stable content address; if another
//! tool's uploads must dedupe against ours, provision BLAKE3 and change one function.

use anyhow::{bail, Result};
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// The manifest file kept in a deployed folder.
pub const MANIFEST_FILE: &str = ".cf-manifest.json";
/// The manifest format this build writes.
pub const MANIFEST_VERSION: u64 = 1;
/// The most files one deployment may hold.
pub const MAX_FILES: usize = 20_000;
/// The largest file one deployment may hold.
pub const MAX_FILE_BYTES: u64 = 25 * 1024 * 1024;
/// Special files sent as deployment parts instead of assets.
pub const SPECIAL_FILES: [&str; 4] = ["_headers", "_redirects", "_routes.json", "_worker.js"];

/// One file to deploy: its path below the folder and its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub path: String,
    pub bytes: Vec<u8>,
    pub key: String,
}

/// The lowercased extension without its dot; empty without one.
#[must_use]
pub fn extension(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => extension,
        _ => "",
    }
}

/// The Pages asset key for one file: SHA-256 of `base64(content) + extension`, 32 hex.
#[must_use]
pub fn asset_key(bytes: &[u8], path: &str) -> String {
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    let mut hasher = Sha256::new();
    hasher.update(encoded.as_bytes());
    hasher.update(extension(path).to_ascii_lowercase().as_bytes());
    hex::encode(hasher.finalize())[..32].to_owned()
}

/// The content type sent with an asset.
#[must_use]
pub fn content_type(path: &str) -> &'static str {
    match extension(path).to_ascii_lowercase().as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "json" => "application/json",
        "txt" => "text/plain; charset=utf-8",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "eot" => "application/vnd.ms-fontobject",
        "pdf" => "application/pdf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "wasm" => "application/wasm",
        "csv" => "text/csv; charset=utf-8",
        "md" => "text/markdown; charset=utf-8",
        "yaml" | "yml" => "application/yaml",
        "map" => "application/json",
        _ => "application/octet-stream",
    }
}

/// Whether a folder-relative path is uploaded: no dot segments, no dotfiles, no
/// `node_modules`, no manifest.
#[must_use]
pub fn deployable(path: &str) -> bool {
    let parts: Vec<&str> = path.split('/').collect();
    !parts.is_empty()
        && parts
            .iter()
            .all(|part| !part.is_empty() && *part != "." && *part != ".." && !part.starts_with('.'))
        && !parts.contains(&"node_modules")
        && path != MANIFEST_FILE
}

/// One file's recorded state.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub hash: String,
    pub bytes: u64,
}

/// The local record of the last deployment from one sandbox folder.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub version: u64,
    pub project: String,
    pub account_id: String,
    pub deployment_id: String,
    pub deployment_url: String,
    pub branch: String,
    pub created_at: u64,
    pub files: BTreeMap<String, FileEntry>,
}

impl Manifest {
    /// Read a manifest, refusing a format written by a different version.
    ///
    /// # Errors
    /// When the bytes are not a manifest or its version is unsupported.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        let manifest: Self = serde_json::from_slice(bytes)?;
        if manifest.version != MANIFEST_VERSION {
            bail!("Unsupported .cf-manifest.json version {}", manifest.version);
        }
        Ok(manifest)
    }

    /// The manifest as stored bytes.
    ///
    /// # Errors
    /// When the value cannot be serialized.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(self)?)
    }

    /// Whether the production deployment moved since this manifest was written.
    #[must_use]
    pub fn stale(&self, current_production: &str) -> bool {
        !current_production.is_empty() && self.deployment_id != current_production
    }
}

/// What changed against the recorded manifest.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    pub added: Vec<String>,
    pub changed: Vec<String>,
    pub removed: Vec<String>,
    pub unchanged: usize,
}

impl Diff {
    /// One line each for the first `limit` names, for a tool result.
    #[must_use]
    pub fn summary(&self, limit: usize) -> String {
        let names = |names: &[String]| {
            let mut shown: Vec<&str> = names.iter().take(limit).map(String::as_str).collect();
            if names.len() > limit {
                shown.push("…");
            }
            shown.join(", ")
        };
        format!(
            "added {}: {}; changed {}: {}; removed {}: {}; unchanged {}",
            self.added.len(),
            names(&self.added),
            self.changed.len(),
            names(&self.changed),
            self.removed.len(),
            names(&self.removed),
            self.unchanged
        )
    }
}

/// Compare `assets` with the recorded manifest.
#[must_use]
pub fn diff(manifest: Option<&Manifest>, assets: &[Asset]) -> Diff {
    let mut diff = Diff::default();
    let Some(manifest) = manifest else {
        diff.added = assets.iter().map(|asset| asset.path.clone()).collect();
        return diff;
    };
    let current: BTreeMap<&str, &Asset> = assets
        .iter()
        .map(|asset| (asset.path.as_str(), asset))
        .collect();
    for asset in assets {
        match manifest.files.get(&asset.path) {
            Some(entry) if entry.hash == asset.key => diff.unchanged += 1,
            Some(_) => diff.changed.push(asset.path.clone()),
            None => diff.added.push(asset.path.clone()),
        }
    }
    for path in manifest.files.keys() {
        if !current.contains_key(path.as_str()) {
            diff.removed.push(path.clone());
        }
    }
    diff
}

/// One part of a multipart form.
pub struct FormFile<'a> {
    pub name: &'a str,
    /// A file part when present; a plain field otherwise.
    pub filename: Option<&'a str>,
    pub content_type: Option<&'a str>,
    pub bytes: &'a [u8],
}

/// A `multipart/form-data` body and its content type, built with CRLF line endings.
#[must_use]
pub fn multipart(boundary: &str, fields: &[(&str, &str)], files: &[FormFile<'_>]) -> Vec<u8> {
    fn part(
        body: &mut Vec<u8>,
        boundary: &str,
        name: &str,
        filename: Option<&str>,
        content_type: Option<&str>,
    ) {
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
    }
    let mut body = Vec::new();
    for (name, value) in fields {
        part(&mut body, boundary, name, None, None);
        body.extend_from_slice(value.as_bytes());
        body.extend_from_slice(b"\r\n");
    }
    for file in files {
        part(
            &mut body,
            boundary,
            file.name,
            file.filename,
            file.content_type,
        );
        body.extend_from_slice(file.bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    body
}

#[cfg(test)]
mod tests;
