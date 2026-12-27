//! Workers rules: `worker.json`, the upload metadata, module content types, the built-in
//! templates, and a bounded multipart reader for a downloaded script.

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

/// The most modules one upload carries.
pub const MAX_MODULES: usize = 32;
/// The most bindings one upload carries.
pub const MAX_BINDINGS: usize = 64;
/// The largest script download read.
pub const MAX_DOWNLOAD_BYTES: usize = 10 * 1024 * 1024;
/// The most parts one downloaded script may hold.
pub const MAX_PARTS: usize = 64;

/// A script name: letters, digits, `_` and `-`.
#[must_use]
pub fn valid_script_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 63
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// A module filename inside the folder: one plain file name.
#[must_use]
pub fn valid_module_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && !name.contains('/')
        && !name.contains('\\')
        && !name.chars().any(char::is_control)
}

/// The upload content type for one module.
#[must_use]
pub fn module_content_type(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, extension)| extension) {
        Some("wasm") => "application/wasm",
        Some("py") => "text/x-python",
        Some("json") | Some("map") => "application/json",
        Some("txt") => "text/plain",
        Some("js" | "mjs") => "application/javascript+module",
        _ => "application/octet-stream",
    }
}

/// A built-in starting point: its files by name and the main module.
pub struct Template {
    pub main: String,
    pub files: Vec<(&'static str, &'static str)>,
}

/// A built-in template by name, if one exists.
#[must_use]
pub fn template(name: &str) -> Option<Template> {
    let (main, source) = match name {
        "hello" => (
            "index.js",
            "export default {\n  async fetch() {\n    return new Response(\"Hello from your Worker\", { status: 200 });\n  },\n};\n",
        ),
        "json-api" => (
            "index.js",
            "export default {\n  async fetch(request) {\n    return Response.json({ ok: true, path: new URL(request.url).pathname });\n  },\n};\n",
        ),
        "static-redirect" => (
            "index.js",
            "export default {\n  async fetch(request, env) {\n    return Response.redirect(env.TARGET, 302);\n  },\n};\n",
        ),
        "kv-cache" => (
            "index.js",
            "export default {\n  async fetch(request, env) {\n    const key = new URL(request.url).pathname;\n    const cached = await env.CACHE.get(key);\n    if (cached !== null) return new Response(cached);\n    const value = `cached at ${new Date().toISOString()}`;\n    await env.CACHE.put(key, value, { expirationTtl: 300 });\n    return new Response(value);\n  },\n};\n",
        ),
        _ => return None,
    };
    Some(Template {
        main: main.to_owned(),
        files: vec![(main, source)],
    })
}

/// `worker.json`: the folder's Worker configuration.
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub main: String,
    pub compatibility_date: Option<String>,
    pub compatibility_flags: Vec<String>,
    pub bindings: Vec<Value>,
}

impl Config {
    /// Read `worker.json` bytes. Unknown fields are ignored so a user can keep notes.
    ///
    /// # Errors
    /// When the JSON is invalid, `main` is not a module name, or a binding is malformed.
    pub fn read(bytes: &[u8]) -> Result<Self> {
        let value: Value = serde_json::from_slice(bytes).context("Invalid worker.json")?;
        let main = value["main"]
            .as_str()
            .filter(|main| valid_module_name(main))
            .ok_or_else(|| anyhow::anyhow!("worker.json needs \"main\" as one module file name"))?
            .to_owned();
        let compatibility_date = match value.get("compatibility_date") {
            None | Some(Value::Null) => None,
            Some(Value::String(date))
                if date.len() == 10 && date.as_bytes()[4] == b'-' && date.as_bytes()[7] == b'-' =>
            {
                Some(date.clone())
            }
            Some(_) => bail!("compatibility_date must be YYYY-MM-DD"),
        };
        let compatibility_flags = value["compatibility_flags"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        let bindings: Vec<Value> = value["bindings"].as_array().cloned().unwrap_or_default();
        if bindings.len() > MAX_BINDINGS {
            bail!("worker.json lists more than {MAX_BINDINGS} bindings");
        }
        for binding in &bindings {
            binding_problem(binding)?;
        }
        Ok(Self {
            main,
            compatibility_date,
            compatibility_flags,
            bindings,
        })
    }

    /// The upload metadata part. Secret bindings stay out of the upload; the secret value is
    /// set separately through `cf_secret_set`, so the model never holds it.
    #[must_use]
    pub fn metadata(&self) -> Value {
        let bindings: Vec<&Value> = self
            .bindings
            .iter()
            .filter(|binding| binding["type"].as_str() != Some("secret_text"))
            .collect();
        let mut metadata = json!({"main_module": self.main, "bindings": bindings});
        if let Some(date) = &self.compatibility_date {
            metadata["compatibility_date"] = json!(date);
        }
        if !self.compatibility_flags.is_empty() {
            metadata["compatibility_flags"] = json!(self.compatibility_flags);
        }
        metadata
    }

    /// The names of secret bindings the folder declares.
    #[must_use]
    pub fn secrets(&self) -> Vec<&str> {
        self.bindings
            .iter()
            .filter(|binding| binding["type"].as_str() == Some("secret_text"))
            .filter_map(|binding| binding["name"].as_str())
            .collect()
    }
}

fn binding_problem(binding: &Value) -> Result<()> {
    let name = binding["name"]
        .as_str()
        .filter(|name| {
            !name.is_empty()
                && name.len() <= 64
                && name
                    .bytes()
                    .next()
                    .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
        .ok_or_else(|| anyhow::anyhow!("each binding needs a JavaScript variable name"))?;
    let companion = match binding["type"].as_str() {
        Some("kv_namespace") => "namespace_id",
        Some("r2_bucket") => "bucket_name",
        Some("d1") => "id",
        Some("plain_text") => "text",
        Some("secret_text") => return Ok(()),
        Some("service") => "service",
        Some("queue") => "queue_name",
        Some("durable_object_namespace") => "class_name",
        Some("json") => "json",
        Some("analytics_engine") => "dataset",
        Some("vectorize") => "index_name",
        Some("hyperdrive") => "id",
        Some("mtls_certificate") => "certificate_id",
        Some("version_metadata" | "ai" | "browser_rendering" | "images" | "assets") => {
            return Ok(())
        }
        Some(_) | None => bail!("binding {name} has an unknown type"),
    };
    if binding[companion].is_null() {
        bail!("binding {name} needs {companion}");
    }
    Ok(())
}

/// One part of a downloaded multipart script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub filename: Option<String>,
    pub content_type: Option<String>,
    pub bytes: Vec<u8>,
}

/// Read a `multipart/form-data` body from a script download.
///
/// # Errors
/// When the content type names no boundary or the body is malformed or too large.
pub fn parse_multipart(content_type: &str, body: &[u8]) -> Result<Vec<Part>> {
    if body.len() > MAX_DOWNLOAD_BYTES {
        bail!(
            "The script download is larger than {} MB",
            MAX_DOWNLOAD_BYTES / 1024 / 1024
        );
    }
    let boundary = content_type
        .split(';')
        .map(str::trim)
        .find_map(|part| part.strip_prefix("boundary="))
        .map(|boundary| boundary.trim_matches('"').to_owned())
        .filter(|boundary| !boundary.is_empty() && boundary.len() <= 200)
        .ok_or_else(|| anyhow::anyhow!("The download named no multipart boundary"))?;
    let delimiter = format!("--{boundary}");
    let mut parts = Vec::new();
    let mut position = find(body, 0, delimiter.as_bytes())
        .ok_or_else(|| anyhow::anyhow!("The download is not multipart"))?;
    loop {
        position += delimiter.len();
        if body[position..].starts_with(b"--") {
            break;
        }
        if body[position..].starts_with(b"\r\n") {
            position += 2;
        }
        let header_end = find(body, position, b"\r\n\r\n")
            .ok_or_else(|| anyhow::anyhow!("A multipart part has no header end"))?;
        let headers = String::from_utf8_lossy(&body[position..header_end]).into_owned();
        let content_start = header_end + 4;
        let next = find(body, content_start, format!("\r\n{delimiter}").as_bytes())
            .ok_or_else(|| anyhow::anyhow!("A multipart part is unfinished"))?;
        if parts.len() == MAX_PARTS {
            bail!("The script holds more than {MAX_PARTS} parts");
        }
        parts.push(part(&headers, &body[content_start..next])?);
        position = next + 2;
    }
    Ok(parts)
}

fn find(body: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    body.get(from..)?
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|offset| from + offset)
}

fn part(headers: &str, bytes: &[u8]) -> Result<Part> {
    let mut name = None;
    let mut filename = None;
    let mut content_type = None;
    for line in headers.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        match key.trim().to_ascii_lowercase().as_str() {
            "content-disposition" => {
                for item in value.split(';').map(str::trim) {
                    if let Some(rest) = item.strip_prefix("name=") {
                        name = Some(rest.trim_matches('"').to_owned());
                    } else if let Some(rest) = item.strip_prefix("filename=") {
                        filename = Some(rest.trim_matches('"').to_owned());
                    }
                }
            }
            "content-type" => content_type = Some(value.to_owned()),
            _ => {}
        }
    }
    let name = name.ok_or_else(|| anyhow::anyhow!("A multipart part has no name"))?;
    Ok(Part {
        name,
        filename,
        content_type,
        bytes: bytes.to_vec(),
    })
}

#[cfg(test)]
mod tests;
