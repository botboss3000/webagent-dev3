//! File tools run inside the worker: list, read, search, edit and write, the
//! Administrator's direct live-checkout edit, and directory-decision candidates
//! ([`decision`]). Ported from the Codebase Admin runner
//! (`abilities/Administrator/codebase_admin/runner.py`), which started a Python
//! process for every call; argument checks, limits, routing refusals and result fields are
//! unchanged. Paths are walked one component at a time from `/` with `O_NOFOLLOW`, so a
//! symlink swapped in after resolution is refused rather than followed.
use rustix::fs::{
    fchmod, flock, fstat, fsync, linkat, mkdirat, openat, renameat, statat, unlinkat, AtFlags, Dir,
    FileType, FlockOperation, Mode, OFlags, Stat, CWD,
};
use rustix::io::Errno;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

mod decision;
mod find;
mod outline;

/// The tools this module runs; everything else goes to the Python worker.
pub const TOOLS: [&str; 7] = [
    "decision_candidates",
    "file_list",
    "file_read",
    "file_search",
    "file_edit",
    "file_write",
    "checkout_edit",
];
/// Reported in every result, replacing the Python runner's 1.1.0.
pub(crate) const IMPLEMENTATION_VERSION: &str = "2.0.0";
const LIMIT: usize = 1024 * 1024;
/// Largest part of one file `file_search` reads, as in a broker draft search.
const SEARCH_FILE_LIMIT: usize = 4 * LIMIT;
/// Matches the broker read bound so one file_read cannot flood the model context.
const READ_LIMIT: usize = 16000;
/// Largest file whose whole text a `focus` read hands the engine's Scout step.
const SCOUT_SOURCE_LIMIT: usize = 2 * LIMIT;
/// A file longer than this, paged by default pages (no `limit`, no `focus`), gets a hint to use
/// `focus` or `outline`; a set range (after a search) does not.
const FOCUS_HINT_LINES: i64 = 400;
const TOO_LARGE: &str = "file exceeds the 32 MiB read limit; use file_search on this path to find \
                         the lines you need";
/// Byte budget of a page read without an explicit `limit`, kept under the 8192-byte
/// big-result report threshold so a short document comes back in pages, not whole.
const DEFAULT_PAGE_BYTES: usize = 6000;
/// Runtime state and other writers' material never change through a source edit.
const CHECKOUT_PRIVATE: [&str; 9] = [
    "data",
    "workspaces",
    "target",
    ".git",
    "build-jobs",
    "deployment-secrets",
    "runtime",
    "rollback",
    "gate-runtime",
];
/// Checkout folders holding runtime state, build output or other writers' material; no
/// tool reads them. Git history stays readable.
pub(crate) const CHECKOUT_HIDDEN: [&str; 8] = [
    "data",
    "workspaces",
    "target",
    "build-jobs",
    "deployment-secrets",
    "runtime",
    "rollback",
    "gate-runtime",
];
const SOURCE_EXCLUDED: [&str; 6] = [
    "data",
    "workspaces",
    "target",
    ".git",
    "build-jobs",
    "deployment-secrets",
];
/// Top-level checkout folders a directory search of the whole checkout skips.
const SEARCH_SKIPPED: [&str; 9] = [
    "build-jobs",
    "workspaces",
    "target",
    "v2_ref",
    "data",
    "rollback",
    "runtime",
    "gate-runtime",
    "host-build-service",
];

/// The fixed places the file tools use.
#[derive(Debug, Clone)]
pub struct Roots {
    /// Per-session workspaces, one folder per session UUID.
    pub workspaces: PathBuf,
    /// The live source checkout; relative paths resolve here when it exists.
    pub live_checkout: PathBuf,
    /// `dispatch.lock` and `shutoff`, the global control files.
    pub control: PathBuf,
    /// The live context configuration holding the search output limits.
    pub context_config: PathBuf,
    /// Workspace preview-port claims, shared with the Python worker's terminals.
    pub port_claims: PathBuf,
    /// The live command limits ([`crate::limits::CommandLimits`]).
    pub command_limits: PathBuf,
}

impl Roots {
    /// The configured roots (`webagent_configuration::paths`); the container layout by default.
    #[must_use]
    pub fn container() -> Self {
        let live_checkout = webagent_configuration::paths::checkout();
        let runtime = webagent_configuration::paths::runtime();
        Self {
            workspaces: webagent_configuration::paths::workspaces(),
            context_config: live_checkout.join("config/context/context-compaction.json"),
            command_limits: live_checkout.join(crate::limits::LIVE_LIMITS),
            live_checkout,
            control: runtime.join("control"),
            port_claims: runtime.join("worker/port-claims"),
        }
    }
}

/// Why a call failed: a stable `error_kind` the review log groups on, and the text the
/// tool returns as its output.
#[derive(Debug)]
pub(crate) enum Failure {
    Rejected(&'static str, String),
    Io(io::Error),
}

impl fmt::Display for Failure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rejected(_, message) => formatter.write_str(message),
            Self::Io(error) => error.fmt(formatter),
        }
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<Errno> for Failure {
    fn from(error: Errno) -> Self {
        Self::Io(error.into())
    }
}

impl From<serde_json::Error> for Failure {
    fn from(error: serde_json::Error) -> Self {
        Self::Rejected("invalid_arguments", error.to_string())
    }
}

fn rejected(message: &str) -> Failure {
    Failure::Rejected("invalid_arguments", message.to_owned())
}

/// A rejection whose cause is not an argument mistake; the kind is what review groups on.
fn rejected_kind(kind: &'static str, message: &str) -> Failure {
    Failure::Rejected(kind, message.to_owned())
}

/// The kind for an OS-level failure, so a missing path is not filed as bad arguments.
fn io_kind(error: &io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::NotFound => "not_found",
        io::ErrorKind::PermissionDenied => "denied",
        io::ErrorKind::AlreadyExists => "already_exists",
        _ => "io_error",
    }
}

type Outcome<T> = Result<T, Failure>;

/// Whether this module runs `name`.
#[must_use]
pub fn handles(name: &str) -> bool {
    TOOLS.contains(&name)
}

/// Whether the app granted this call live-checkout access. It sends `trusted.checkout`
/// only for tools of an installed, loaded Codebase Admin ability; without it, file tools
/// and commands reach only the session workspace. The File Manager does not use this path.
#[must_use]
pub fn checkout_granted(request: &Value) -> bool {
    request["trusted"]["checkout"] == true
}

/// Runs one worker request for a file tool and returns its result object.
#[must_use]
pub fn call(roots: &Roots, request: &Value) -> Value {
    let (base, name, args) = match admit(roots, request) {
        Ok(admitted) => admitted,
        Err(failure) => return failed(&failure),
    };
    let granted = checkout_granted(request);
    if name == "decision_candidates" {
        // A worker tool of its own, not a Codebase Admin one: no routing or runner fields.
        return match args {
            Value::Object(args) => decision::candidates(roots, &base, args, granted),
            _ => Err(rejected("Unsupported decision arguments")),
        }
        .unwrap_or_else(|failure| failed(&failure));
    }
    if name == "checkout_edit" && !granted {
        return failed(&rejected_kind(
            "denied_path",
            "Live-checkout edits need the Codebase Admin ability",
        ));
    }
    let mut result = match route(roots, name, args)
        .and_then(|args| operation(roots, &base, &args, name, granted, sent_search(request)))
    {
        Ok(result) => result,
        Err(failure) => failed(&failure),
    };
    result["implementation_version"] = json!(IMPLEMENTATION_VERSION);
    result["plugin_revision"] = Value::Null;
    result
}

pub(crate) fn failed(failure: &Failure) -> Value {
    let text = failure.to_string();
    let cut = text
        .char_indices()
        .nth(4096)
        .map_or(text.len(), |(at, _)| at);
    let kind = match failure {
        Failure::Rejected(kind, _) => *kind,
        Failure::Io(error) => io_kind(error),
    };
    json!({"status":"failed","error_kind":kind,"output":&text[..cut]})
}

/// Holds the dispatch lock while checking the shutoff switch and the workspace, as the
/// Python worker does; the lock is released before any file effect.
pub(crate) fn admit<'a>(
    roots: &Roots,
    request: &'a Value,
) -> Outcome<(PathBuf, &'a str, &'a Value)> {
    let lock = File::open(roots.control.join("dispatch.lock"))?;
    flock(&lock, FlockOperation::LockExclusive)?;
    if std::fs::read_to_string(roots.control.join("shutoff"))?.trim() != "0" {
        return Err(rejected_kind("execution_disabled", "execution disabled"));
    }
    // The workspace is the app's, never the model's argument: its problems have their own
    // kind, so they are not counted as the agent's mistakes (docs/auto-plus.md).
    let workspace = request
        .get("workspace")
        .ok_or_else(|| rejected_kind("workspace_missing", "'workspace'"))?;
    let base = workspace_path(roots, workspace)
        .map_err(|failure| rejected_kind("workspace_missing", &failure.to_string()))?;
    let name = request["name"].as_str().unwrap_or_default();
    // An absent argument object is an empty one.
    let args = request.get("arguments").unwrap_or(&EMPTY_OBJECT);
    drop(lock);
    Ok((base, name, args))
}

static EMPTY_OBJECT: std::sync::LazyLock<Value> = std::sync::LazyLock::new(|| json!({}));

fn workspace_path(roots: &Roots, session: &Value) -> Outcome<PathBuf> {
    let session = session
        .as_str()
        .ok_or_else(|| rejected("invalid workspace identifier"))?;
    let parsed =
        uuid_text(session).ok_or_else(|| rejected("badly formed hexadecimal UUID string"))?;
    if parsed != session {
        return Err(rejected("invalid workspace identifier"));
    }
    let root = std::fs::canonicalize(&roots.workspaces)?;
    let path = root.join(session);
    match std::fs::DirBuilder::new().mode(0o770).create(&path) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists && path.is_dir() => {}
        result => result?,
    }
    let meta = std::fs::symlink_metadata(&path)?;
    if meta.file_type().is_symlink() || std::fs::canonicalize(&path)?.parent() != Some(&root) {
        return Err(rejected("invalid workspace"));
    }
    Ok(path)
}

/// The canonical hyphenated lowercase form of a UUID, as Python's `str(uuid.UUID(text))`.
pub(crate) fn uuid_text(text: &str) -> Option<String> {
    let mut hex: String = text
        .trim_start_matches("urn:")
        .trim_start_matches("uuid:")
        .chars()
        .filter(|c| !matches!(c, '{' | '}' | '-'))
        .collect();
    if hex.len() != 32 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    hex.make_ascii_lowercase();
    Some(format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    ))
}

fn is_given(args: &Map<String, Value>, key: &str) -> bool {
    args.get(key).is_some_and(|value| !value.is_null())
}

/// The runner's routing: refuses the cases that belong to the broker or are malformed,
/// and returns the arguments the file effect runs with.
fn route(roots: &Roots, name: &str, args: &Value) -> Outcome<Map<String, Value>> {
    let Value::Object(args) = args else {
        return Err(rejected("Unsupported Codebase Admin contract"));
    };
    let broker = || rejected("Only file effects execute in the plugin process");
    if is_given(args, "task_id") {
        return Err(if name == "checkout_edit" {
            rejected("Task scope unsupported")
        } else {
            broker()
        });
    }
    let present: Map<String, Value> = args
        .iter()
        .filter(|(_, value)| !value.is_null())
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let live_prefix = format!("{}/", roots.live_checkout.display());
    if name == "checkout_edit" {
        let raw = args
            .get("path")
            .and_then(Value::as_str)
            .filter(|raw| !raw.is_empty())
            .ok_or_else(|| rejected("path is required"))?;
        let relative = raw.strip_prefix(&live_prefix).unwrap_or(raw);
        let first = relative.split('/').next().unwrap_or_default();
        if relative.starts_with('/')
            || relative
                .split('/')
                .any(|part| matches!(part, "" | "." | ".."))
            || CHECKOUT_PRIVATE.contains(&first)
        {
            return Err(rejected_kind(
                "denied_path",
                "Path must be checkout-relative and outside runtime state: use build-service/host.py, not /code/build-service/host.py (the same file)",
            ));
        }
        if args.contains_key("content")
            == (args.contains_key("old_text") || args.contains_key("edits"))
        {
            return Err(rejected(
                "Pass content to write a file, or old_text and new_text (or edits) to edit one",
            ));
        }
        let mut routed = present;
        routed.insert(
            "path".into(),
            json!(roots.live_checkout.join(relative).to_string_lossy()),
        );
        return Ok(routed);
    }
    if matches!(name, "file_edit" | "file_write") {
        if let Some(raw) = args.get("path").and_then(Value::as_str) {
            if raw.starts_with(&live_prefix) || (!raw.is_empty() && !raw.starts_with('/')) {
                let relative = raw.strip_prefix(&live_prefix).unwrap_or(raw);
                let first = relative.split('/').next().unwrap_or_default();
                if relative
                    .split('/')
                    .any(|part| matches!(part, "" | "." | ".."))
                    || SOURCE_EXCLUDED.contains(&first)
                {
                    return Err(rejected_kind(
                        "denied_path",
                        "Source path excluded; use the owning runtime/workspace API",
                    ));
                }
                return Err(broker());
            }
        }
    }
    let mut live = present;
    live.remove("task_id");
    if live.contains_key("request_id") || live.contains_key("expected_inputs_sha256") {
        return Err(rejected_kind(
            "denied_path",
            "Task write arguments require task_id; live fallback denied",
        ));
    }
    Ok(live)
}

/// `os.path.realpath(path, strict=False)`: follows the symlinks of components that exist
/// and keeps the missing tail as written, with `..` applied after resolution.
fn resolve(path: &Path) -> PathBuf {
    let mut resolved = PathBuf::from("/");
    let mut pending: Vec<OsString> = path
        .components()
        .rev()
        .map(|part| part.as_os_str().to_owned())
        .collect();
    let mut links = 0;
    while let Some(part) = pending.pop() {
        match part.as_bytes() {
            b"/" | b"" | b"." => continue,
            b".." => {
                resolved.pop();
                continue;
            }
            _ => {}
        }
        let candidate = resolved.join(&part);
        let link =
            std::fs::symlink_metadata(&candidate).is_ok_and(|meta| meta.file_type().is_symlink());
        if !link || links >= 40 {
            resolved = candidate;
            continue;
        }
        links += 1;
        match std::fs::read_link(&candidate) {
            Ok(target) => {
                if target.is_absolute() {
                    resolved = PathBuf::from("/");
                }
                pending.extend(
                    target
                        .components()
                        .rev()
                        .map(|part| part.as_os_str().to_owned()),
                );
            }
            Err(_) => resolved = candidate,
        }
    }
    resolved
}

const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// An OS error worded as Python reports it, naming the path component, so agents see the
/// same text as before.
fn os_error(error: Errno, name: &OsStr) -> Failure {
    let error = io::Error::from(error);
    let kind = io_kind(&error);
    let text = error.to_string();
    let description = text.split(" (os error").next().unwrap_or_default();
    Failure::Rejected(
        kind,
        format!(
            "[Errno {}] {description}: '{}'",
            error.raw_os_error().unwrap_or_default(),
            name.to_string_lossy()
        ),
    )
}

/// Most names a missing `file_search` path lists from its nearest existing folder.
const NEAREST_NAMES: usize = 40;

/// The refusal for a `file_search` path that does not exist: the whole requested path and,
/// when the nearest existing folder (`directory`, at the resolved `parts`) is inside the
/// workspace `base` or the granted `checkout`, what it contains.
fn missing_search_path(
    error: Errno,
    raw: &str,
    directory: &OwnedFd,
    parts: &[&OsStr],
    base: &Path,
    checkout: Option<&Path>,
) -> Failure {
    let refusal = os_error(error, OsStr::new(raw));
    let folder = Path::new("/").join(parts.iter().collect::<PathBuf>());
    let Some(root) = checkout
        .into_iter()
        .chain([base])
        .find(|root| folder.starts_with(root))
    else {
        return refusal;
    };
    let Ok((mut names, mut more)) = entries(directory, 10_000) else {
        return refusal;
    };
    let checkout_top = checkout == Some(folder.as_path());
    names.sort();
    let mut listed: Vec<String> = names
        .iter()
        .filter_map(|name| {
            let text = String::from_utf8_lossy(name);
            if checkout_top
                && (SEARCH_SKIPPED.contains(&text.as_ref())
                    || CHECKOUT_HIDDEN.contains(&text.as_ref()))
            {
                return None;
            }
            let stat = statat(
                directory,
                OsStr::from_bytes(name),
                AtFlags::SYMLINK_NOFOLLOW,
            )
            .ok()?;
            match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory => Some(format!("{text}/")),
                FileType::RegularFile => Some(text.into_owned()),
                _ => None,
            }
        })
        .collect();
    more |= listed.len() > NEAREST_NAMES;
    listed.truncate(NEAREST_NAMES);
    let shown = match folder.strip_prefix(root) {
        Ok(rest) if !raw.starts_with('/') && rest.as_os_str().is_empty() => Path::new("."),
        Ok(rest) if !raw.starts_with('/') => rest,
        _ => folder.as_path(),
    };
    let contents = if listed.is_empty() {
        "nothing".to_owned()
    } else {
        listed.join(", ")
    };
    Failure::Rejected(
        "not_found",
        format!(
            "{refusal}. Nearest existing folder '{}' contains: {contents}{}",
            shown.display(),
            if more { " (and more)" } else { "" }
        ),
    )
}

/// `openat` relative to `directory`, with Python's error wording.
fn open_at(directory: &OwnedFd, name: &OsStr, flags: OFlags) -> Outcome<OwnedFd> {
    openat(directory, name, flags | OFlags::CLOEXEC, Mode::empty())
        .map_err(|error| os_error(error, name))
}

fn regular(stat: &Stat) -> bool {
    FileType::from_raw_mode(stat.st_mode) == FileType::RegularFile
}

fn permission_bits(stat: &Stat) -> u32 {
    stat.st_mode & 0o7777
}

/// Device, inode, modification time and size: a file is unchanged when all four match.
fn identity(stat: &Stat) -> (u64, u64, i64, i64, i64) {
    (
        stat.st_dev,
        stat.st_ino,
        stat.st_mtime,
        stat.st_mtime_nsec as i64,
        stat.st_size,
    )
}

fn read_up_to(file: &mut File, limit: usize) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.take(limit as u64).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn int_argument(args: &Map<String, Value>, key: &str, default: i64) -> Option<i64> {
    match args.get(key) {
        None => Some(default),
        Some(value) => value.as_i64(),
    }
}

/// Removes a temporary file on every exit path.
struct Temporary<'a> {
    directory: &'a OwnedFd,
    name: String,
}

impl Drop for Temporary<'_> {
    fn drop(&mut self) {
        // Already published or never created: nothing to remove.
        let _ = unlinkat(self.directory, self.name.as_str(), AtFlags::empty());
    }
}

fn temporary_name(kind: &str) -> String {
    format!(".v3-{kind}-{}", uuid::Uuid::new_v4().simple())
}

fn operation(
    roots: &Roots,
    base: &Path,
    args: &Map<String, Value>,
    name: &str,
    granted: bool,
    sent: Option<&Value>,
) -> Outcome<Value> {
    // checkout_edit is the one direct live-checkout edit; policy can deny it alone. The worker
    // only prepares it: the broker writes the bytes (stream D2, security spec BUILD-4).
    let checkout = name == "checkout_edit";
    let name = match (checkout, args.contains_key("content")) {
        (true, true) => "file_write",
        (true, false) => "file_edit",
        _ => name,
    };
    let raw = match args.get("path") {
        None => ".",
        Some(Value::String(raw)) => raw.as_str(),
        Some(_) => return Err(rejected("path must be text")),
    };
    let live = granted && roots.live_checkout.is_dir();
    let default_root = if live { &roots.live_checkout } else { base };
    let target = resolve(&default_root.join(raw));
    let writes = matches!(name, "file_write" | "file_edit");
    if writes && live && !checkout {
        let checkout_root = std::fs::canonicalize(&roots.live_checkout)?;
        let checkout_meta = std::fs::metadata(&checkout_root)?;
        let same = |path: &Path| {
            std::fs::metadata(path).is_ok_and(|meta| {
                (meta.dev(), meta.ino()) == (checkout_meta.dev(), checkout_meta.ino())
            })
        };
        if target.starts_with(&checkout_root) || target.ancestors().skip(1).any(same) {
            return Err(rejected(
                "Source writes require broker-owned task routing; direct source effects denied",
            ));
        }
    }
    let checkout_top = confine(roots, base, &target, live && (checkout || !writes), granted)?;
    let parts: Vec<&OsStr> = target
        .components()
        .filter_map(|part| match part {
            Component::Normal(part) => Some(part),
            _ => None,
        })
        .collect();
    let mut directory = openat(CWD, "/", DIRECTORY, Mode::empty())?;
    let (leaf, folders) = match parts.split_last() {
        Some((leaf, folders)) => (*leaf, folders),
        None => (OsStr::new("."), &[][..]),
    };
    let relative = if checkout {
        target
            .strip_prefix(resolve(&roots.live_checkout))
            .ok()
            .and_then(Path::to_str)
            .filter(|relative| !relative.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| {
                rejected_kind(
                    "denied_path",
                    "Path must be checkout-relative and outside runtime state: use build-service/host.py, not /code/build-service/host.py (the same file)",
                )
            })?
    } else {
        String::new()
    };
    let missing = |error: Errno, directory: &OwnedFd, found: &[&OsStr]| {
        let checkout = live.then(|| resolve(&roots.live_checkout));
        missing_search_path(error, raw, directory, found, base, checkout.as_deref())
    };
    for (depth, part) in folders.iter().enumerate() {
        if name == "file_write" && !checkout {
            match mkdirat(&directory, *part, Mode::from_raw_mode(0o770)) {
                Ok(()) => fsync(&directory)?,
                Err(Errno::EXIST) => {}
                Err(error) => return Err(error.into()),
            }
        }
        directory = match openat(
            &directory,
            *part,
            DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(folder) => folder,
            // A new checkout file's missing folders are created by the broker.
            Err(Errno::NOENT) if checkout && name == "file_write" => {
                return prepare_write(None, &relative, args);
            }
            Err(error @ (Errno::NOENT | Errno::NOTDIR)) if name == "file_search" => {
                return Err(missing(error, &directory, &folders[..depth]));
            }
            Err(error) => return Err(os_error(error, part)),
        };
    }
    let mut scan_limited = false;
    let output = match name {
        "file_edit" if checkout => return prepare_edit(&directory, leaf, args, &relative),
        "file_write" if checkout => {
            return prepare_write(Some((&directory, leaf)), &relative, args)
        }
        "file_edit" => return edit(&directory, leaf, args),
        "file_write" => write(&directory, leaf, args)?,
        "file_read" => return read(&directory, leaf, args),
        "file_list" if args.contains_key("pattern") => {
            // A pattern lists matching file paths under the folder, recursively.
            let mut walk = Map::new();
            walk.insert("file_glob".into(), args["pattern"].clone());
            walk.insert("names_only".into(), Value::Bool(true));
            search(
                roots,
                &directory,
                leaf,
                &walk,
                raw,
                checkout_top,
                sent,
                &mut scan_limited,
            )?
        }
        "file_list" => return list(&directory, leaf, args),
        "file_search"
            if matches!(
                statat(&directory, leaf, AtFlags::SYMLINK_NOFOLLOW),
                Err(Errno::NOENT)
            ) =>
        {
            return Err(missing(Errno::NOENT, &directory, folders));
        }
        "file_search" => search(
            roots,
            &directory,
            leaf,
            args,
            raw,
            checkout_top,
            sent,
            &mut scan_limited,
        )?,
        _ => return Err(rejected("unknown tool")),
    };
    let output = match output {
        Written::Uncertain => {
            return Ok(json!({"status":"uncertain",
                "output":"File published; durability confirmation failed"}))
        }
        Written::Text(text) => text,
    };
    let encoded = output.as_bytes();
    let cut = &encoded[..encoded.len().min(LIMIT)];
    let mut result = json!({"status":"success","output":String::from_utf8_lossy(cut),
        "truncated":encoded.len() > LIMIT || scan_limited});
    // Brace globs are expanded rather than refused; the result says so.
    if name == "file_search"
        && args
            .get("file_glob")
            .and_then(Value::as_str)
            .is_some_and(|glob| brace_expanded(glob).len() > 1)
    {
        result["corrections"] = json!(["glob braces expanded"]);
        result["warning"] =
            json!("file_glob {a,b} braces were expanded into one pattern per alternative.");
    }
    Ok(result)
}

/// File tools reach only this session's workspace and the checkout's source files;
/// runtime state, other sessions' workspaces and the rest of the container stay out.
/// `source` allows the checkout (reads and checkout_edit). Returns whether `target` is the
/// checkout root, whose runtime folders a walk skips.
/// Rejects `target` unless it is in `base` or, when `source`, in the checkout's source
/// files. `granted` says whether the call may see the checkout at all, for the message.
pub(super) fn confine(
    roots: &Roots,
    base: &Path,
    target: &Path,
    source: bool,
    granted: bool,
) -> Outcome<bool> {
    let checkout = if source && roots.live_checkout.is_dir() {
        let root = std::fs::canonicalize(&roots.live_checkout)?;
        target.strip_prefix(&root).ok().map(Path::to_path_buf)
    } else {
        None
    };
    let in_source = checkout.as_ref().is_some_and(|rest| {
        rest.components().next().is_none_or(|first| {
            !CHECKOUT_HIDDEN
                .iter()
                .any(|name| first.as_os_str() == *name)
        })
    });
    if !in_source && !target.starts_with(base) && !granted {
        return Err(rejected_kind(
            "denied_path",
            &format!(
                "Path {} is outside the readable root: this session's workspace {}",
                target.display(),
                base.display()
            ),
        ));
    }
    if !in_source && !target.starts_with(base) {
        return Err(rejected_kind(
            "denied_path",
            &format!(
                "Path {} is outside the readable roots: this session's workspace {} and the source checkout {}. Broker task trees and build-jobs are not readable: read a task's draft with broker_id and a source-relative path, and another task's state with build_work status and task_id; installed broker releases are built from build-service/ in the source checkout",
                target.display(),
                base.display(),
                roots.live_checkout.display()
            ),
        ));
    }
    Ok(in_source && checkout.is_some_and(|rest| rest.as_os_str().is_empty()))
}

enum Written {
    Text(String),
    Uncertain,
}

fn hex_digest(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// Most `edits` one `file_edit` call applies.
const MAX_EDITS: usize = 20;

/// The fields one edit may use: `old_text`/`new_text`, or `start_line`/`end_line`/`new_text`.
const EDIT_KEYS: [&str; 4] = ["old_text", "new_text", "start_line", "end_line"];

/// One requested change: exact text to replace, or whole lines `first..=last` (from 1).
enum Edit<'a> {
    Text(&'a str, &'a str),
    Lines(u64, u64, &'a str),
}

/// The edits a call asks for: one given at the top level, or `edits` (1 to [`MAX_EDITS`]),
/// never both. Null counts as absent, since some providers send every declared field.
fn edit_list(args: &Map<String, Value>) -> Outcome<Vec<Edit<'_>>> {
    let present = |key: &str| args.get(key).filter(|value| !value.is_null());
    let Some(edits) = present("edits") else {
        return Ok(vec![one_edit(args)?]);
    };
    if EDIT_KEYS.iter().any(|key| present(key).is_some()) {
        return Err(rejected(
            "file_edit takes edits or old_text/new_text (or start_line/end_line), not both",
        ));
    }
    let edits = edits
        .as_array()
        .filter(|edits| (1..=MAX_EDITS).contains(&edits.len()))
        .ok_or_else(|| rejected("edits must list 1 to 20 edits"))?;
    edits
        .iter()
        .map(|edit| {
            let edit = edit
                .as_object()
                .filter(|edit| edit.keys().all(|key| EDIT_KEYS.contains(&key.as_str())))
                .ok_or_else(|| {
                    rejected(
                        "each edit takes old_text and new_text, or start_line, end_line and new_text",
                    )
                })?;
            one_edit(edit)
        })
        .collect()
}

/// One edit from its fields: a line range when start_line or end_line is given, otherwise
/// nonempty old text; new text is required either way.
fn one_edit(fields: &Map<String, Value>) -> Outcome<Edit<'_>> {
    let present = |key: &str| fields.get(key).filter(|value| !value.is_null());
    let new = present("new_text")
        .ok_or_else(|| rejected("'new_text'"))?
        .as_str()
        .ok_or_else(|| rejected("new_text must be text"))?;
    if present("start_line").is_some() || present("end_line").is_some() {
        if present("old_text").is_some() {
            return Err(rejected(
                "an edit takes old_text or start_line/end_line, not both",
            ));
        }
        let line = |key: &str| {
            present(key)
                .and_then(Value::as_u64)
                .filter(|line| *line >= 1)
        };
        let (Some(first), Some(last)) = (line("start_line"), line("end_line")) else {
            return Err(rejected(
                "start_line and end_line must both be line numbers from 1",
            ));
        };
        return Ok(Edit::Lines(first, last, new));
    }
    let old = present("old_text")
        .ok_or_else(|| rejected("'old_text'"))?
        .as_str()
        .filter(|text| !text.is_empty())
        .ok_or_else(|| rejected("old_text must be nonempty text"))?;
    Ok(Edit::Text(old, new))
}

/// Start positions of every non-overlapping match of `needle` in `haystack`.
fn matches_of(haystack: &[u8], needle: &[u8]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(next) = find(&haystack[from..], needle) {
        found.push(from + next);
        from += next + needle.len();
    }
    found
}

/// `text` with one level of backslash escaping removed (`\\` to `\`, `\"` to `"`, `\'` to
/// `'`): the usual mistake when a model copies a line that already holds escapes.
fn unescaped_once(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(&next) = chars.peek() {
                if matches!(next, '\\' | '"' | '\'') {
                    out.push(next);
                    chars.next();
                    continue;
                }
            }
        }
        out.push(c);
    }
    out
}

/// The span of the one run of whole lines in `text` that equals `old` line by line once
/// leading and trailing spaces are ignored, from the first line's first non-space character
/// to the last line's last one; `None` when there is no such run or several.
fn loose_span(text: &str, old: &str) -> Option<(usize, usize)> {
    let mut want: Vec<&str> = old.split('\n').map(str::trim).collect();
    while want.first() == Some(&"") {
        want.remove(0);
    }
    while want.last() == Some(&"") {
        want.pop();
    }
    if want.is_empty() {
        return None;
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let mut starts = Vec::with_capacity(lines.len());
    let mut at = 0;
    for line in &lines {
        starts.push(at);
        at += line.len() + 1;
    }
    let mut found = (0..(lines.len() + 1).saturating_sub(want.len())).filter(|&i| {
        want.iter()
            .enumerate()
            .all(|(k, w)| lines[i + k].trim() == *w)
    });
    let first = found.next()?;
    if found.next().is_some() {
        return None;
    }
    let last = first + want.len() - 1;
    Some((
        starts[first] + lines[first].len() - lines[first].trim_start().len(),
        starts[last] + lines[last].trim_end().len(),
    ))
}

fn bigrams(text: &str) -> std::collections::HashSet<(char, char)> {
    text.chars().zip(text.chars().skip(1)).collect()
}

/// For a zero match: the file line most like old_text's first non-blank line, and how their
/// backslashes differ, so the retry fixes the actual difference.
fn closest_line_hint(text: &str, old: &str) -> String {
    let probe = old
        .split('\n')
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let want = bigrams(probe);
    if want.len() < 3 {
        return String::new();
    }
    let mut best: Option<(usize, &str)> = None;
    let mut best_score = 0.0;
    for (index, line) in text.split('\n').enumerate() {
        let have = bigrams(line.trim());
        if have.is_empty() {
            continue;
        }
        let score =
            2.0 * want.intersection(&have).count() as f64 / (want.len() + have.len()) as f64;
        if score > best_score {
            best = Some((index + 1, line));
            best_score = score;
        }
    }
    let Some((number, line)) = best.filter(|_| best_score >= 0.5) else {
        return String::new();
    };
    let shown: String = line.trim().chars().take(200).collect();
    let mut hint = format!(" Closest is line {number}: {shown}.");
    if text.contains("\r\n") && old.contains('\n') && !old.contains('\r') {
        hint += " The file uses CRLF line endings and your old_text has bare newlines.";
    }
    if line.trim() == probe {
        // The first line is right, so name the first later line that differs.
        let file_lines: Vec<&str> = text.split('\n').collect();
        let sent: Vec<&str> = old
            .split('\n')
            .skip_while(|l| l.trim().is_empty())
            .collect();
        for (offset, want) in sent.iter().enumerate().skip(1) {
            let have = file_lines.get(number - 1 + offset).copied().unwrap_or("");
            if want.trim_end_matches('\r') != have.trim_end_matches('\r') {
                let have: String = have.chars().take(200).collect();
                let want: String = want.chars().take(200).collect();
                hint += &format!(
                    " Your old_text line {} differs from file line {}: the file has \"{have}\" \
                     where you sent \"{want}\".",
                    offset + 1,
                    number + offset
                );
                break;
            }
        }
    }
    let (sent, held) = (probe.matches('\\').count(), line.matches('\\').count());
    if sent != held {
        hint += &format!(
            " That line has {held} backslashes where your old_text has {sent}: copy backslashes \
             exactly as file_read shows them, without escaping them again."
        );
    }
    hint
}

const LINE_EDIT_HINT: &str = " Or replace by line number instead: start_line and end_line \
                              with new_text, plus expected_sha256 from your file_read. Not sure \
                              where the code is now: call file_edit with only path and locate (a \
                              sentence naming the code) for its current lines and sha256.";

/// Where one old_text edit applies: an exact single match, else the same text with one
/// level of escaping removed (new_text unescaped too), else a match that ignores leading
/// and trailing spaces. Zero or several matches refuse with what to do next.
fn text_span(
    original: &[u8],
    label: &str,
    old: &str,
    new: &str,
    notes: &mut Vec<String>,
) -> Outcome<(usize, usize, Vec<u8>)> {
    let exact = matches_of(original, old.as_bytes());
    if exact.len() == 1 {
        return Ok((exact[0], exact[0] + old.len(), new.as_bytes().to_vec()));
    }
    if exact.len() > 1 {
        return Err(rejected_kind(
            "ambiguous_match",
            &format!(
                "{label} must match exactly once but matched {} times; no edit was applied. \
                 Add surrounding lines to old_text until it matches only once",
                exact.len()
            ),
        ));
    }
    let text = std::str::from_utf8(original).ok();
    let plain = unescaped_once(old);
    if plain != old {
        if let [at] = matches_of(original, plain.as_bytes())[..] {
            notes.push(format!(
                "{label} matched after removing one level of backslash escaping; new_text was \
                 unescaped the same way"
            ));
            return Ok((at, at + plain.len(), unescaped_once(new).into_bytes()));
        }
    }
    if let Some((start, end)) = text.and_then(|text| loose_span(text, old)) {
        notes.push(format!(
            "{label} matched only when leading and trailing spaces were ignored"
        ));
        return Ok((start, end, new.as_bytes().to_vec()));
    }
    let hint = text
        .map(|text| closest_line_hint(text, old))
        .unwrap_or_default();
    Err(rejected_kind(
        "ambiguous_match",
        &format!(
            "{label} must match exactly once but matched 0 times; no edit was applied. Reread \
             the file and copy old_text exactly, including whitespace.{hint}{LINE_EDIT_HINT}"
        ),
    ))
}

/// Where one line-range edit applies: whole lines `first..=last`. new_text replaces them,
/// keeping a final newline when the replaced lines had one. Needs expected_sha256 so the
/// numbers match the file the model read.
fn line_span(
    original: &[u8],
    label: &str,
    (first, last, new): (u64, u64, &str),
    hashed: bool,
) -> Outcome<(usize, usize, Vec<u8>)> {
    if !hashed {
        return Err(rejected(&format!(
            "{label}: a line-range edit needs expected_sha256 from the file_read the line \
             numbers came from"
        )));
    }
    let lines: Vec<&[u8]> = original.split_inclusive(|b| *b == b'\n').collect();
    let count = lines.len() as u64;
    if first > last || last > count {
        return Err(rejected(&format!(
            "{label}: start_line and end_line must be line numbers with 1 <= start_line <= \
             end_line <= {count} (the file's line count)"
        )));
    }
    let (first, last) = (first as usize, last as usize);
    let start: usize = lines[..first - 1].iter().map(|line| line.len()).sum();
    let end = start
        + lines[first - 1..last]
            .iter()
            .map(|line| line.len())
            .sum::<usize>();
    let mut new = new.as_bytes().to_vec();
    if !new.is_empty() && !new.ends_with(b"\n") && lines[last - 1].ends_with(b"\n") {
        new.push(b'\n');
    }
    Ok((start, end, new))
}

/// `original` with every edit applied, plus notes on any fallback match used. Each edit is
/// located in the original and matched spans may not overlap; any failure rejects the whole
/// call, so the file gets every replacement or none.
fn replaced(original: &[u8], edits: &[Edit<'_>], hashed: bool) -> Outcome<(Vec<u8>, Vec<String>)> {
    let single = edits.len() == 1;
    let mut notes = Vec::new();
    let mut spans = Vec::with_capacity(edits.len());
    for (index, edit) in edits.iter().enumerate() {
        let (label, span) = match *edit {
            Edit::Text(old, new) => {
                let label = if single {
                    "old_text".to_owned()
                } else {
                    format!("edits[{}].old_text", index + 1)
                };
                let span = text_span(original, &label, old, new, &mut notes)?;
                (label, span)
            }
            Edit::Lines(first, last, new) => {
                let label = if single {
                    "line edit".to_owned()
                } else {
                    format!("edits[{}]", index + 1)
                };
                let span = line_span(original, &label, (first, last, new), hashed)?;
                (label, span)
            }
        };
        spans.push((span.0, span.1, span.2, label));
    }
    spans.sort_unstable_by_key(|span| span.0);
    for pair in spans.windows(2) {
        if pair[1].0 < pair[0].1 {
            return Err(rejected(&format!(
                "{} and {} overlap; merge them into one edit",
                pair[0].3, pair[1].3
            )));
        }
    }
    let mut updated = Vec::with_capacity(original.len());
    let mut cursor = 0;
    for (start, end, new, _) in spans {
        updated.extend_from_slice(&original[cursor..start]);
        updated.extend_from_slice(&new);
        cursor = end;
    }
    updated.extend_from_slice(&original[cursor..]);
    Ok((updated, notes))
}

/// The file `leaf`'s current bytes, their status and digest, and the bytes after the
/// requested replacements; checked against `expected_sha256` and the size limit.
fn edited(
    directory: &OwnedFd,
    leaf: &OsStr,
    args: &Map<String, Value>,
) -> Outcome<(Vec<u8>, Stat, String, Vec<String>)> {
    if leaf == "." {
        return Err(rejected("path must name a file"));
    }
    let edits = edit_list(args)?;
    let expected = match args.get("expected_sha256") {
        None | Some(Value::Null) => None,
        Some(Value::String(hash)) if hex_digest(hash) => Some(hash.as_str()),
        Some(_) => return Err(rejected("invalid expected_sha256")),
    };
    let mut source = File::from(open_at(
        directory,
        leaf,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK,
    )?);
    let original_stat = fstat(&source)?;
    if !regular(&original_stat) {
        return Err(rejected_kind(
            "unsupported",
            "only regular files are supported",
        ));
    }
    let original = read_up_to(&mut source, LIMIT + 1)?;
    drop(source);
    if original.len() > LIMIT {
        return Err(rejected_kind("too_large", "file content exceeds limit"));
    }
    let digest = hex::encode(Sha256::digest(&original));
    if expected.is_some_and(|hash| hash != digest) {
        return Err(rejected_kind(
            "changed_since_read",
            &format!(
                "file changed since inspection; no edit was applied. Its current sha256 is \
                 {digest}: reread the file, make old_text match the current text, then retry \
                 with that expected_sha256"
            ),
        ));
    }
    let (updated, notes) = replaced(&original, &edits, expected.is_some())?;
    if updated.len() > LIMIT {
        return Err(rejected_kind("too_large", "file content exceeds limit"));
    }
    Ok((updated, original_stat, digest, notes))
}

fn edit(directory: &OwnedFd, leaf: &OsStr, args: &Map<String, Value>) -> Outcome<Value> {
    let (updated, original_stat, digest, notes) = edited(directory, leaf, args)?;
    let mode = permission_bits(&original_stat);
    let temporary = Temporary {
        directory,
        name: temporary_name("edit"),
    };
    let mut file = File::from(openat(
        directory,
        temporary.name.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(mode),
    )?);
    file.write_all(&updated)?;
    file.flush()?;
    fsync(&file)?;
    fchmod(&file, Mode::from_raw_mode(mode))?;
    let current = statat(directory, leaf, AtFlags::SYMLINK_NOFOLLOW)?;
    if !regular(&current) || identity(&current) != identity(&original_stat) {
        return Err(rejected_kind(
            "changed_since_read",
            "file changed since inspection",
        ));
    }
    renameat(directory, temporary.name.as_str(), directory, leaf)?;
    fsync(directory)?;
    let mut result = json!({"status":"success","output":"edited","previous_sha256":digest,
        "sha256":hex::encode(Sha256::digest(&updated))});
    if !notes.is_empty() {
        result["edit_notes"] = json!(notes);
    }
    Ok(result)
}

/// The first position of `needle` in `haystack`; matches never overlap a previous one.
fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// What `checkout_edit` hands back instead of writing: the broker request (`checkout_write`
/// `write`) the app sends with the agent's user as author. `expected` is the digest the
/// bytes were prepared from (empty for a new file), so the broker never overwrites a change
/// made in between.
fn prepared(relative: &str, bytes: &[u8], expected: &str, output: &str) -> Value {
    use base64::Engine as _;
    let (content, encoding) = match std::str::from_utf8(bytes) {
        Ok(text) => (text.to_owned(), "utf-8"),
        Err(_) => (
            base64::engine::general_purpose::STANDARD.encode(bytes),
            "base64",
        ),
    };
    json!({"status":"prepared","output":output,
        "previous_sha256":(!expected.is_empty()).then_some(expected),
        "write":{"action":"write","path":relative,"content":content,"encoding":encoding,
            "expected_sha256":expected}})
}

fn prepare_edit(
    directory: &OwnedFd,
    leaf: &OsStr,
    args: &Map<String, Value>,
    relative: &str,
) -> Outcome<Value> {
    let (updated, _, digest, notes) = edited(directory, leaf, args)?;
    let mut result = prepared(relative, &updated, &digest, "edited");
    if !notes.is_empty() {
        result["edit_notes"] = json!(notes);
    }
    Ok(result)
}

/// `checkout_edit` with `content`: the current digest of the file in `existing` (its folder
/// and name; `None` when a folder on the way is missing), checked against
/// `expected_sha256` when given.
fn prepare_write(
    existing: Option<(&OwnedFd, &OsStr)>,
    relative: &str,
    args: &Map<String, Value>,
) -> Outcome<Value> {
    if is_given(args, "mode") || is_given(args, "delete") {
        return Err(rejected(
            "checkout_edit takes content, or old_text and new_text (or edits)",
        ));
    }
    let Some(Value::String(content)) = args.get("content") else {
        return Err(rejected("content must be text"));
    };
    if content.len() > LIMIT {
        return Err(rejected_kind("too_large", "file content exceeds limit"));
    }
    let current = match existing {
        None => None,
        Some((directory, leaf)) => {
            match openat(
                directory,
                leaf,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            ) {
                Err(Errno::NOENT) => None,
                Err(error) => return Err(os_error(error, leaf)),
                Ok(file) => {
                    let mut file = File::from(file);
                    if !regular(&fstat(&file)?) {
                        return Err(rejected_kind(
                            "unsupported",
                            "only regular files are supported",
                        ));
                    }
                    let bytes = read_up_to(&mut file, LIMIT + 1)?;
                    if bytes.len() > LIMIT {
                        return Err(rejected_kind("too_large", "file content exceeds limit"));
                    }
                    Some(hex::encode(Sha256::digest(&bytes)))
                }
            }
        }
    };
    let expected = match args.get("expected_sha256") {
        None | Some(Value::Null) => None,
        Some(Value::String(hash)) if hex_digest(hash) => Some(hash.as_str()),
        Some(_) => return Err(rejected("invalid expected_sha256")),
    };
    if expected.is_some_and(|hash| Some(hash) != current.as_deref()) {
        return Err(rejected_kind(
            "changed_since_read",
            "file changed since inspection",
        ));
    }
    Ok(prepared(
        relative,
        content.as_bytes(),
        current.as_deref().unwrap_or_default(),
        "written",
    ))
}

fn write(directory: &OwnedFd, leaf: &OsStr, args: &Map<String, Value>) -> Outcome<Written> {
    if is_given(args, "mode") {
        return Err(rejected(
            "mode applies only to broker task files; omit it to create or replace a workspace file, or use file_edit for a small in-place change",
        ));
    }
    if leaf == "." {
        return Err(rejected("path must name a file"));
    }
    let content = match (is_given(args, "delete"), args.get("content")) {
        (false, Some(Value::String(content))) => content.as_bytes(),
        _ => {
            return Err(rejected(
                "file_write needs content here; delete applies only to broker task files",
            ))
        }
    };
    if content.len() > LIMIT {
        return Err(rejected_kind("too_large", "file content exceeds limit"));
    }
    let previous = match statat(directory, leaf, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) => Some(stat),
        Err(Errno::NOENT) => None,
        Err(error) => return Err(os_error(error, leaf)),
    };
    if previous.as_ref().is_some_and(|stat| !regular(stat)) {
        return Err(rejected_kind(
            "unsupported",
            "only regular files are supported",
        ));
    }
    let mode = previous.as_ref().map_or(0o660, permission_bits);
    let temporary = Temporary {
        directory,
        name: temporary_name("write"),
    };
    let mut file = File::from(openat(
        directory,
        temporary.name.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?);
    file.write_all(content)?;
    file.flush()?;
    fchmod(&file, Mode::from_raw_mode(mode))?;
    fsync(&file)?;
    match &previous {
        // linkat publishes atomically and refuses a concurrently created path.
        None => linkat(
            directory,
            temporary.name.as_str(),
            directory,
            leaf,
            AtFlags::empty(),
        )?,
        Some(previous) => {
            let current = statat(directory, leaf, AtFlags::SYMLINK_NOFOLLOW)?;
            if !regular(&current) || identity(&current) != identity(previous) {
                return Err(rejected_kind(
                    "changed_since_read",
                    "file changed during write",
                ));
            }
            renameat(directory, temporary.name.as_str(), directory, leaf)?;
        }
    }
    if fsync(directory).is_err() {
        return Ok(Written::Uncertain);
    }
    Ok(Written::Text("written".into()))
}

fn read(directory: &OwnedFd, leaf: &OsStr, args: &Map<String, Value>) -> Outcome<Value> {
    let offset = int_argument(args, "offset", 1)
        .filter(|offset| (1..=10_000_000).contains(offset))
        .ok_or_else(|| rejected("offset must be a positive line number"))?;
    let asked = int_argument(args, "limit", 2000)
        .filter(|limit| *limit >= 1)
        .ok_or_else(|| rejected("limit must be a positive number of lines"))?;
    // A limit over the page maximum is read as the maximum, with a warning, not refused.
    let clamped = args.contains_key("limit") && asked > READ_MAX_LINES;
    let limit = if clamped {
        READ_MAX_LINES
    } else {
        asked.min(2000)
    };
    let budget = if args.contains_key("limit") {
        READ_LIMIT
    } else {
        DEFAULT_PAGE_BYTES
    };
    let file = File::from(open_at(
        directory,
        leaf,
        OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::RDONLY,
    )?);
    let stat = fstat(&file)?;
    if !regular(&stat) {
        return Err(rejected_kind(
            "unsupported",
            "only regular files are supported",
        ));
    }
    if stat.st_size > (32 * LIMIT) as i64 {
        return Err(rejected(TOO_LARGE));
    }
    if args.get("outline") == Some(&Value::Bool(true)) {
        return outline_of(file, leaf);
    }
    // A `focus` read also hands the engine the whole text and its named blocks; the engine's
    // Scout step keeps only the part matching the focus and drops this field before the
    // result reaches a model.
    let scout_source = match args.get("focus") {
        Some(Value::String(_)) if stat.st_size <= SCOUT_SOURCE_LIMIT as i64 => {
            Some(scout_source(&file, leaf)?)
        }
        _ => None,
    };
    let mut reader = BufReader::new(file);
    let (mut output, mut output_size, mut total, mut size) = (Vec::new(), 0, 0_i64, 0);
    let (mut next_offset, mut truncated, mut cut_line) = (None, false, None);
    // The whole file's digest, which file_edit takes as expected_sha256 (needed for line ranges).
    let mut hasher = Sha256::new();
    loop {
        let mut line = Vec::new();
        (&mut reader)
            .take(LIMIT as u64 + 1)
            .read_until(b'\n', &mut line)?;
        if line.is_empty() {
            break;
        }
        hasher.update(&line);
        size += line.len();
        if size > 32 * LIMIT || line.len() > LIMIT {
            return Err(rejected(TOO_LARGE));
        }
        total += 1;
        if total < offset || next_offset.is_some() {
            continue;
        }
        if total >= offset + limit || output_size + line.len() > budget {
            if !output.is_empty() {
                truncated = true;
                next_offset = Some(total);
                continue;
            }
            // A single line over the full budget (minified JSON) is cut, not returned whole;
            // one under it fills the page alone even when the default page is smaller.
            if line.len() > READ_LIMIT {
                truncated = true;
                line.truncate(READ_LIMIT);
                cut_line = Some(total);
            }
        }
        output_size += line.len();
        output.extend_from_slice(&line);
    }
    let mut result = json!({"status":"success","output":String::from_utf8_lossy(&output),
        "offset":offset,"limit":limit,"total_lines":total,"next_offset":next_offset,
        "truncated":truncated,"returned_bytes":output_size,"full_bytes":size,
        "sha256":hex::encode(hasher.finalize())});
    if let Some(source) = scout_source {
        result["scout_source"] = source;
    }
    if clamped {
        result["corrections"] = json!(["limit clamped"]);
        result["warning"] = json!(format!(
            "limit {asked} is over the {READ_MAX_LINES}-line maximum, so {READ_MAX_LINES} lines were read{}.",
            next_offset.map_or(String::new(), |next| format!("; continue with offset {next}"))
        ));
    }
    if let Some(line) = cut_line {
        result["hint"] = json!(format!(
            "Line {line} was cut at {READ_LIMIT} bytes; for single-line files use file_search or python to extract fields."
        ));
    } else if args.get("focus").is_some() && stat.st_size > SCOUT_SOURCE_LIMIT as i64 {
        result["hint"] = json!(
            "This file is over 2 MiB, too large for focus: use file_search on this path, then read \
             the matching lines with offset and limit."
        );
    } else if let (Some(next), true, false, false) = (
        next_offset,
        total > FOCUS_HINT_LINES,
        args.contains_key("focus"),
        args.contains_key("limit"),
    ) {
        result["hint"] = json!(format!(
            "This file has {total} lines. To find one part, call again with focus (a sentence \
             naming it), or outline: true for its layout, instead of paging; to read on, continue \
             with offset {next}."
        ));
    } else if let (Some(next), false) = (next_offset, args.contains_key("limit")) {
        result["hint"] = json!(format!(
            "Default page ends at {DEFAULT_PAGE_BYTES} bytes; continue with offset {next}, or set limit for a larger page."
        ));
    }
    Ok(result)
}

/// The whole text of `file` (read from its start without moving its offset) and its named
/// blocks, for the engine's Scout step.
fn scout_source(file: &File, leaf: &OsStr) -> Outcome<Value> {
    use std::os::unix::fs::FileExt;
    let mut data = vec![0; SCOUT_SOURCE_LIMIT];
    let mut read = 0;
    while read < data.len() {
        let count = file.read_at(&mut data[read..], read as u64)?;
        if count == 0 {
            break;
        }
        read += count;
    }
    data.truncate(read);
    let text = String::from_utf8_lossy(&data).into_owned();
    let blocks: Vec<Value> = outline::blocks(&leaf.to_string_lossy(), &text)
        .iter()
        .map(|block| json!({"start":block.start,"end":block.end,"name":block.name}))
        .collect();
    Ok(json!({"text":text,"blocks":blocks}))
}

/// The file's named blocks with line ranges instead of its lines, so a read can target one span.
fn outline_of(mut file: File, leaf: &OsStr) -> Outcome<Value> {
    let mut data = Vec::new();
    (&mut file)
        .take((32 * LIMIT) as u64)
        .read_to_end(&mut data)?;
    let text = String::from_utf8_lossy(&data);
    let blocks = outline::blocks(&leaf.to_string_lossy(), &text);
    let output = if blocks.is_empty() {
        "No named blocks found; read the file in pages or search it instead.".to_owned()
    } else {
        outline::render(&blocks, 400)
    };
    Ok(json!({"status":"success","output":output,"outline":true,
        "total_lines":text.lines().count(),"blocks":blocks.len()}))
}

/// Entry names of an open directory, without `.` and `..`, stopping at `cap`.
fn entries(directory: &OwnedFd, cap: usize) -> Outcome<(Vec<Vec<u8>>, bool)> {
    let mut names = Vec::new();
    for entry in Dir::read_from(directory)? {
        let entry = entry?;
        let name = entry.file_name().to_bytes();
        if name == b"." || name == b".." {
            continue;
        }
        if names.len() >= cap {
            return Ok((names, true));
        }
        names.push(name.to_vec());
    }
    Ok((names, false))
}

fn list(directory: &OwnedFd, leaf: &OsStr, args: &Map<String, Value>) -> Outcome<Value> {
    let folder = open_at(directory, leaf, DIRECTORY)?;
    let (mut names, limited) = entries(&folder, 10_000)?;
    let offset = int_argument(args, "offset", 0).filter(|offset| *offset >= 0);
    let limit = int_argument(args, "limit", 100).filter(|limit| (1..=100).contains(limit));
    let (Some(offset), Some(limit)) = (offset, limit) else {
        return Err(rejected("bounded directory page required"));
    };
    names.sort();
    let start = usize::try_from(offset)
        .unwrap_or(usize::MAX)
        .min(names.len());
    let end = start.saturating_add(limit as usize).min(names.len());
    let selected: Vec<String> = names[start..end]
        .iter()
        .map(|name| String::from_utf8_lossy(name).into_owned())
        .collect();
    let next = offset + selected.len() as i64;
    Ok(
        json!({"status":"success","output":selected.join("\n"),"offset":offset,
        "next_offset":next,"has_more":end < names.len(),"truncated":limited}),
    )
}

/// `search_output_bytes` and `search_line_bytes` from the live context configuration,
/// read on every search so a change applies without a restart.
/// The search limits the app sent with this call (`trusted.limits.search`, stream D1), so a
/// worker without the checkout keeps the live values; the live file at `path` otherwise.
pub(crate) fn sent_search(request: &Value) -> Option<&Value> {
    request["trusted"]["limits"].get("search")
}

fn search_limits(sent: Option<&Value>, path: &Path) -> Outcome<(usize, usize)> {
    let config: Value = match sent {
        Some(sent) => sent.clone(),
        None => match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => json!({}),
            Err(error) => return Err(error.into()),
        },
    };
    let number = |key: &str, default: i64| match config.get(key) {
        None => Some(default),
        Some(value) => value.as_i64(),
    };
    match (
        number("search_output_bytes", 32768),
        number("search_line_bytes", 2048),
        number("tool_result_preview_bytes", 8192),
    ) {
        (Some(output), Some(line), Some(preview))
            if (4096..=262_144).contains(&output)
                && (128..=8192).contains(&line)
                && line <= output
                && preview > 0 =>
        {
            // Stay inside the context preview (with room for the cut-short note and JSON
            // escaping), so a big search says it is incomplete instead of being cut silently.
            let output = output.min(preview * 3 / 4).max(line);
            Ok((output as usize, line as usize))
        }
        _ => Err(rejected("invalid context search limits")),
    }
}

/// How long one file_search may take: 5 s. The unit tests allow more, so on a busy machine they
/// still stop at the budget they are about.
const SEARCH_TIME: Duration = Duration::from_secs(if cfg!(test) { 300 } else { 5 });

/// One file_search call's budgets and findings.
struct Search<'a> {
    query: &'a str,
    regex: bool,
    comments_only: bool,
    file_glob: &'a str,
    /// The searched folder's label prefix, so path globs can be relative to it.
    root: &'a str,
    /// List matching paths only (file_list with a pattern); never read contents.
    names_only: bool,
    output_bytes: usize,
    line_bytes: usize,
    found: Vec<String>,
    size: usize,
    entries_left: i64,
    bytes_left: i64,
    deadline: Instant,
    limited: bool,
    /// The search starts at the checkout root, so runtime folders there are skipped.
    checkout_top: bool,
    /// Collect named blocks for a plain-language lookup instead of matching lines.
    find: bool,
    blocks: Vec<find::Candidate>,
    /// Inside a folder search, files over [`SEARCH_FILE_LIMIT`] or holding a NUL byte (binaries,
    /// databases) are skipped and named here instead of cutting the search short.
    skip_large: bool,
    skipped: Vec<String>,
    /// Why the scan stopped early, and the file (with its line, 0 when not started) it stopped in.
    stop: Option<(&'static str, String, usize)>,
    /// Top-level entries under the search path that were not searched, or only partly.
    unsearched: Vec<String>,
    /// Show each matched line up to `line_bytes` instead of cutting it at [`SHORT_LINE`].
    full_lines: bool,
    /// The byte length of each content match's file label in `found`, for grouping by file.
    label_lens: Vec<usize>,
}

/// Characters of a matched line shown by default; `full_lines` shows up to the line budget.
const SHORT_LINE: usize = 120;
/// The most lines one file_read page returns; a larger limit is clamped to it.
const READ_MAX_LINES: i64 = 200;

/// The most patterns the braces of one glob may name.
const MAX_ALTERNATIVES: usize = 64;
/// Characters one glob holds: a search filter, and a file_list pattern naming several files.
const MAX_GLOB: usize = 200;
/// Characters one search query holds (#583).
const MAX_QUERY: usize = 500;
const MAX_LIST_PATTERN: usize = 1000;

/// Expands `{a,b}` braces in a glob into one pattern per alternative. It stops one past
/// [`MAX_ALTERNATIVES`], which callers refuse.
fn brace_expanded(pattern: &str) -> Vec<String> {
    let Some(open) = pattern.find('{') else {
        return vec![pattern.to_owned()];
    };
    let Some(close) = pattern[open..].find('}').map(|at| open + at) else {
        return vec![pattern.to_owned()];
    };
    let (head, tail) = (&pattern[..open], &pattern[close + 1..]);
    pattern[open + 1..close]
        .split(',')
        .flat_map(|alternative| brace_expanded(&format!("{head}{alternative}{tail}")))
        .take(MAX_ALTERNATIVES + 1)
        .collect()
}

/// Content matches grouped under their file with a per-file count.
fn grouped(found: &[String], label_lens: &[usize]) -> String {
    let mut out = Vec::new();
    let mut at = 0;
    while at < found.len() {
        let label = &found[at][..label_lens[at]];
        let end = (at..found.len())
            .find(|&next| &found[next][..label_lens[next]] != label)
            .unwrap_or(found.len());
        let count = end - at;
        out.push(format!(
            "{label} ({count} match{})",
            if count == 1 { "" } else { "es" }
        ));
        for (entry, len) in found[at..end].iter().zip(&label_lens[at..end]) {
            out.push(format!("  {}", &entry[len + 1..]));
        }
        at = end;
    }
    out.join("\n")
}

fn comment_markers(label: &str) -> &'static [&'static str] {
    let suffix = Path::new(label)
        .extension()
        .map(|extension| extension.to_string_lossy().to_lowercase());
    match suffix.as_deref() {
        Some("py" | "sh" | "toml" | "yaml" | "yml") => &["#"],
        Some("rs" | "js" | "ts" | "c" | "h") => &["//", "/*", "*", "*/"],
        Some("css") => &["/*", "*", "*/"],
        _ => &[],
    }
}

/// Python's `str.splitlines()` line boundaries.
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let boundary = matches!(
            c,
            '\n' | '\r'
                | '\x0b'
                | '\x0c'
                | '\x1c'
                | '\x1d'
                | '\x1e'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if boundary {
            lines.push(&text[start..at]);
            let mut end = at + c.len_utf8();
            if c == '\r' && chars.peek().is_some_and(|(_, next)| *next == '\n') {
                chars.next();
                end += 1;
            }
            start = end;
        }
    }
    if start < text.len() {
        lines.push(&text[start..]);
    }
    lines
}

/// Python's `fnmatch.fnmatchcase`: `*`, `?`, `[seq]` and `[!seq]`, case-sensitive, where
/// `*` also matches `/`.
fn glob_matches(name: &str, pattern: &str) -> bool {
    let expanded = brace_expanded(pattern);
    if expanded.len() != 1 || expanded[0] != pattern {
        return expanded.iter().any(|one| glob_matches(name, one));
    }
    let name: Vec<char> = name.chars().collect();
    let pattern: Vec<char> = pattern.chars().collect();
    let (mut n, mut p) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if p < pattern.len() {
            match pattern[p] {
                '*' => {
                    star = Some((p, n));
                    p += 1;
                    continue;
                }
                '?' => {
                    n += 1;
                    p += 1;
                    continue;
                }
                '[' => {
                    if let Some((matched, next)) = class_matches(&pattern, p, name[n]) {
                        if matched {
                            n += 1;
                            p = next;
                            continue;
                        }
                    } else if name[n] == '[' {
                        n += 1;
                        p += 1;
                        continue;
                    }
                }
                literal if literal == name[n] => {
                    n += 1;
                    p += 1;
                    continue;
                }
                _ => {}
            }
        }
        match star {
            Some((star_p, star_n)) => {
                p = star_p + 1;
                n = star_n + 1;
                star = Some((star_p, star_n + 1));
            }
            None => return false,
        }
    }
    pattern[p..].iter().all(|c| *c == '*')
}

/// Matches `c` against the `[...]` class starting at `start`; `None` when the bracket is
/// unclosed and therefore literal, as in `fnmatch`.
fn class_matches(pattern: &[char], start: usize, c: char) -> Option<(bool, usize)> {
    let mut i = start + 1;
    let negate = pattern.get(i) == Some(&'!');
    if negate {
        i += 1;
    }
    let first = i;
    let mut matched = false;
    while i < pattern.len() && (pattern[i] != ']' || i == first) {
        if pattern.get(i + 1) == Some(&'-') && pattern.get(i + 2).is_some_and(|end| *end != ']') {
            if pattern[i] <= c && c <= pattern[i + 2] {
                matched = true;
            }
            i += 3;
        } else {
            if pattern[i] == c {
                matched = true;
            }
            i += 1;
        }
    }
    if i >= pattern.len() {
        return None;
    }
    Some((matched != negate, i + 1))
}

/// Drops the backslash before punctuation that is never special in a regex (`\"` `\'` `\/`
/// and similar), which older ripgrep refuses as an unrecognized escape.
fn plain_escapes(query: &str) -> String {
    let mut out = String::with_capacity(query.len());
    let mut chars = query.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.peek() {
                Some(&next) if "\"'/`:=,;@%!_".contains(next) => continue,
                Some(&next) => {
                    out.push(c);
                    out.push(next);
                    chars.next();
                    continue;
                }
                None => {}
            }
        }
        out.push(c);
    }
    out
}

/// Line numbers `rg` reports for `query` in `data`, bounded by the search deadline; `None`
/// when the deadline passed first.
fn regex_lines(query: &str, data: &[u8], deadline: Instant) -> Outcome<Option<Vec<usize>>> {
    let query = &plain_escapes(query);
    let mut child = Command::new("rg")
        .args([
            "--line-number",
            "--no-heading",
            "--color",
            "never",
            "--max-count",
            "1001",
            "--max-columns",
            "1",
            "--max-columns-preview",
            "-e",
            query,
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| rejected("rg input unavailable"))?;
    let input = data.to_vec();
    let feeder = std::thread::spawn(move || {
        // rg may stop reading early; a broken pipe is expected then.
        let _ = stdin.write_all(&input);
    });
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| rejected("rg output unavailable"))?;
    let reader = std::thread::spawn(move || {
        let mut output = Vec::new();
        let _ = stdout.read_to_end(&mut output);
        output
    });
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break Some(status);
        }
        if Instant::now() >= deadline.max(Instant::now() + Duration::from_millis(10)) {
            break None;
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    let Some(status) = status else {
        let _ = child.kill();
        let _ = child.wait();
        let _ = feeder.join();
        let _ = reader.join();
        return Ok(None);
    };
    let _ = feeder.join();
    let output = reader.join().unwrap_or_default();
    if !matches!(status.code(), Some(0 | 1)) {
        return Err(rejected(
            "invalid search regex: use ripgrep (Rust regex) syntax matched one line at a time, \
             without look-around or backreferences, and put \\ before ( ) [ ] { } . * + ? ^ $ | \\ \
             to match them literally. A query containing | is always read as a regex; \
             otherwise omit regex for a literal search",
        ));
    }
    Ok(Some(
        output
            .split(|byte| *byte == b'\n')
            .filter_map(|row| {
                let number = row.split(|byte| *byte == b':').next()?;
                std::str::from_utf8(number).ok()?.parse().ok()
            })
            .collect(),
    ))
}

/// A `find` lookup's first stage outside the worker, for `webagent-v3 --find-eval`: scores the
/// named blocks under `path` (relative to `checkout`) with the live budgets and returns the
/// worker's candidate JSON. The checkout's runtime folders are skipped as in a live search.
pub fn find_lookup(
    checkout: &Path,
    path: &str,
    query: &str,
    limits: Option<&Value>,
) -> Result<String, String> {
    let limits = find::Limits::from_value(limits).map_err(str::to_owned)?;
    let root = openat(
        CWD,
        checkout,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|error| error.to_string())?;
    let target = if path == "." {
        root
    } else {
        open_at(
            &root,
            OsStr::new(path),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        )
        .map_err(|failure| failure.to_string())?
    };
    lookup(target, path, query, path == ".", limits)
        .map(|(text, _)| text)
        .map_err(|failure| failure.to_string())
}

/// Folders whose children a `find` lookup scans as separate areas, so one large folder can
/// neither use up the scan budget nor fill the candidate list.
const FIND_AREA_PARENTS: [&str; 4] = ["abilities", "crates", "crates/modules", "web"];

/// One area of a `find` lookup: whole folders, or the loose files of a parent folder.
struct Area {
    name: String,
    folders: Vec<(OwnedFd, String)>,
    files: Vec<(OwnedFd, String)>,
}

/// A `find` scan with the lookup budgets: more time than a line search, since it outlines
/// every source file under its area.
fn finder(query: &str, limits: find::Limits) -> Search<'_> {
    Search {
        query,
        regex: false,
        comments_only: false,
        file_glob: "",
        root: "",
        names_only: false,
        output_bytes: usize::MAX,
        line_bytes: 0,
        found: Vec::new(),
        size: 0,
        entries_left: limits.entries,
        bytes_left: (32 * LIMIT) as i64,
        deadline: Instant::now() + Duration::from_secs(limits.seconds),
        limited: false,
        checkout_top: false,
        find: true,
        blocks: Vec::new(),
        skip_large: false,
        skipped: Vec::new(),
        stop: None,
        unsearched: Vec::new(),
        full_lines: false,
        label_lens: Vec::new(),
    }
}

/// Split `folder` into areas: a folder in [`FIND_AREA_PARENTS`] (or the checkout top) is
/// opened up, each other folder is one area, and a parent's loose files form one more.
fn find_areas(
    folder: OwnedFd,
    prefix: &str,
    checkout_top: bool,
    areas: &mut Vec<Area>,
) -> Outcome<()> {
    if !checkout_top && !FIND_AREA_PARENTS.contains(&prefix) {
        areas.push(Area {
            name: prefix.to_owned(),
            folders: vec![(folder, prefix.to_owned())],
            files: Vec::new(),
        });
        return Ok(());
    }
    let (mut names, _) = entries(&folder, 10_000)?;
    names.sort();
    let mut loose = Area {
        name: if prefix.is_empty() { "." } else { prefix }.to_owned(),
        folders: Vec::new(),
        files: Vec::new(),
    };
    for name in names {
        let entry = String::from_utf8_lossy(&name).into_owned();
        if checkout_top
            && (SEARCH_SKIPPED.contains(&entry.as_str())
                || CHECKOUT_HIDDEN.contains(&entry.as_str()))
        {
            continue;
        }
        let Ok(child) = openat(
            &folder,
            OsStr::from_bytes(&name),
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        ) else {
            continue;
        };
        let label = if prefix.is_empty() {
            entry
        } else {
            format!("{prefix}/{entry}")
        };
        match FileType::from_raw_mode(fstat(&child)?.st_mode) {
            FileType::Directory => find_areas(child, &label, false, areas)?,
            FileType::RegularFile => loose.files.push((child, label)),
            _ => {}
        }
    }
    if !loose.files.is_empty() {
        areas.push(loose);
    }
    Ok(())
}

/// A plain-language lookup's first stage: each area is scanned on its own thread with its own
/// budget, then all blocks are scored together and each area keeps its share of candidates.
fn lookup(
    target: OwnedFd,
    raw: &str,
    query: &str,
    checkout_top: bool,
    limits: find::Limits,
) -> Outcome<(String, bool)> {
    let mut areas = Vec::new();
    match FileType::from_raw_mode(fstat(&target)?.st_mode) {
        FileType::RegularFile => areas.push(Area {
            name: raw.to_owned(),
            folders: Vec::new(),
            files: vec![(target, raw.to_owned())],
        }),
        FileType::Directory => {
            find_areas(
                target,
                if raw == "." { "" } else { raw },
                checkout_top,
                &mut areas,
            )?;
        }
        _ => return Err(rejected("search path must be a regular file or directory")),
    }
    let scanned: Vec<Outcome<(String, Vec<find::Candidate>, bool)>> = std::thread::scope(|scope| {
        let handles: Vec<_> = areas
            .iter()
            .map(|area| {
                scope.spawn(move || {
                    let mut search = finder(query, limits);
                    for (folder, label) in &area.folders {
                        search.scan_dir(folder, label, 0)?;
                    }
                    for (file, label) in &area.files {
                        search.scan_file(file, label)?;
                    }
                    Ok((area.name.clone(), search.blocks, search.limited))
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle
                    .join()
                    .unwrap_or_else(|_| Err(rejected_kind("io_error", "a find scan failed")))
            })
            .collect()
    });
    let mut limited = false;
    let mut found = Vec::with_capacity(scanned.len());
    for area in scanned {
        let (name, blocks, cut) = area?;
        limited |= cut;
        found.push((name, blocks));
    }
    Ok((find::output(&found, query, limited, limits), limited))
}

impl Search<'_> {
    fn scan_file(&mut self, file: &OwnedFd, label: &str) -> Outcome<()> {
        if !self.file_glob.is_empty() {
            let name = Path::new(label)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            // `dir/**/x` also matches `dir/x`, and a path glob may be relative to the search path.
            let zero_dirs = self.file_glob.replace("**/", "");
            let relative = label
                .strip_prefix(self.root)
                .map_or(label, |rest| rest.trim_start_matches('/'));
            let matches = |pattern: &str| {
                glob_matches(label, pattern)
                    || glob_matches(&name, pattern)
                    || glob_matches(relative, pattern)
            };
            if !matches(self.file_glob) && !matches(&zero_dirs) {
                return Ok(());
            }
            if self.names_only {
                // Name listing: report the path without reading the file.
                let encoded = label.len() + usize::from(!self.found.is_empty());
                if self.size + encoded > self.output_bytes || self.found.len() >= 200 {
                    self.halt("output budget (200 results or the byte cap)", label, 0);
                    return Ok(());
                }
                self.found.push(label.to_owned());
                self.size += encoded;
                return Ok(());
            }
        }
        if self.bytes_left <= 0 {
            self.halt("48 MiB read budget", label, 0);
            return Ok(());
        }
        let mut reader = File::from(file.try_clone()?);
        let want = (SEARCH_FILE_LIMIT + 1).min(self.bytes_left as usize);
        // The first page tells a binary, which is then not read on.
        let mut data = read_up_to(&mut reader, want.min(8192))?;
        let binary = data.contains(&0);
        if !(self.skip_large && binary) {
            data.extend(read_up_to(&mut reader, want - data.len())?);
        }
        self.bytes_left -= data.len() as i64;
        if self.skip_large && (binary || data.len() > SEARCH_FILE_LIMIT) {
            // Not text worth searching: it costs only what was read and never ends the search.
            self.bytes_left += data.len() as i64;
            self.skipped.push(label.to_owned());
            return Ok(());
        }
        // The first 4 MiB are searched, or what the whole search may still read.
        let cut = if data.len() > SEARCH_FILE_LIMIT {
            Some("4 MiB per-file budget")
        } else if data.len() == want && !read_up_to(&mut reader, 1)?.is_empty() {
            Some("48 MiB read budget")
        } else {
            None
        };
        data.truncate(SEARCH_FILE_LIMIT);
        let text = String::from_utf8_lossy(&data);
        if let Some(why) = cut {
            // The reader continues from the next line.
            let next = split_lines(&text).len() + 1;
            self.halt(why, label, next);
        }
        if self.find {
            let named = outline::blocks(label, &text);
            if self.blocks.len() + named.len() > find::MAX_BLOCKS {
                self.limited = true;
                return Ok(());
            }
            let lines: Vec<&str> = text.lines().collect();
            self.blocks.extend(find::candidates(label, &lines, &named));
            return Ok(());
        }
        let hits = if self.regex && !self.query.is_empty() {
            match regex_lines(self.query, &data, self.deadline)? {
                None => {
                    self.halt("time budget (5 s)", label, 0);
                    return Ok(());
                }
                Some(hits) => {
                    if hits.len() > 1000 {
                        self.limited = true;
                    }
                    Some(hits)
                }
            }
        } else {
            None
        };
        let markers = comment_markers(label);
        // Each match names its enclosing block once, so a read can target that span.
        let mut blocks: Option<Vec<outline::Block>> = None;
        let mut last_block = None;
        for (index, line) in split_lines(&text).into_iter().enumerate() {
            let index = index + 1;
            if Instant::now() >= self.deadline {
                self.halt("time budget (5 s)", label, index);
                return Ok(());
            }
            if self.comments_only && !markers.iter().any(|m| line.trim_start().starts_with(m)) {
                continue;
            }
            if !self.query.is_empty() {
                let hit = match &hits {
                    Some(hits) => hits.contains(&index),
                    None => line.contains(self.query),
                };
                if !hit {
                    continue;
                }
            }
            let mut shown = line.to_owned();
            let cap = if self.full_lines {
                self.line_bytes
            } else {
                SHORT_LINE.min(self.line_bytes)
            };
            if line.chars().count() > cap {
                let start = if !self.query.is_empty() && !self.regex {
                    line.find(self.query)
                        .map_or(0, |at| line[..at].chars().count())
                        .saturating_sub(cap / 3)
                } else {
                    0
                };
                shown = line.chars().skip(start).take(cap).collect();
                shown.push_str(" …[line clipped]");
                // The short default cut is by design; only a full line over the budget lost content.
                self.limited |= self.full_lines;
            }
            let blocks = blocks.get_or_insert_with(|| outline::blocks(label, &text));
            let mut result = format!("{label}:{index}:{shown}");
            if let Some(block) = outline::enclosing(blocks, index) {
                if last_block != Some((block.start, block.end)) {
                    last_block = Some((block.start, block.end));
                    result.push_str(&format!("  ⟨{} {}-{}⟩", block.name, block.start, block.end));
                }
            }
            // A new file adds its group header line.
            let header = match (self.found.last(), self.label_lens.last()) {
                (Some(last), Some(&len)) if &last[..len] == label => 0,
                _ => label.len() + 16,
            };
            let encoded = result.len() + usize::from(!self.found.is_empty()) + header;
            if self.size + encoded > self.output_bytes || self.found.len() >= 200 {
                self.halt("output budget (200 matches or the byte cap)", label, index);
                return Ok(());
            }
            self.found.push(result);
            self.label_lens.push(label.len());
            self.size += encoded;
        }
        Ok(())
    }

    /// Records the first reason the scan stopped; later checks see it and stop too.
    fn halt(&mut self, why: &'static str, label: &str, line: usize) {
        self.limited = true;
        if self.stop.is_none() {
            self.stop = Some((why, label.to_owned(), line));
        }
    }

    fn scan_dir(&mut self, folder: &OwnedFd, prefix: &str, depth: usize) -> Outcome<()> {
        if depth > 32 {
            self.halt("folder depth budget (32)", prefix, 0);
            return Ok(());
        }
        let cap = usize::try_from(self.entries_left.max(0)).unwrap_or(0);
        let (mut names, limited) = entries(folder, cap)?;
        if limited {
            self.halt("10000-entry budget", prefix, 0);
        }
        names.sort();
        if depth == 0 && self.checkout_top {
            // Source folders first, so a repo-wide walk does not spend its entry budget elsewhere.
            names.sort_by_key(|name| !matches!(name.as_slice(), b"crates" | b"src"));
        }
        let label_of = |entry: &str| {
            if prefix.is_empty() {
                entry.to_owned()
            } else {
                Path::new(prefix).join(entry).to_string_lossy().into_owned()
            }
        };
        let names: Vec<_> = names
            .into_iter()
            .map(|name| {
                let entry = String::from_utf8_lossy(&name).into_owned();
                (name, entry)
            })
            .filter(|(_, entry)| {
                depth != 0
                    || !self.checkout_top
                    || !(SEARCH_SKIPPED.contains(&entry.as_str())
                        || CHECKOUT_HIDDEN.contains(&entry.as_str()))
            })
            .collect();
        for (at, (name, entry)) in names.iter().enumerate() {
            let label = label_of(entry);
            let why = if self.entries_left <= 0 {
                Some("10000-entry budget")
            } else if self.bytes_left <= 0 {
                Some("48 MiB read budget")
            } else if Instant::now() >= self.deadline {
                Some("time budget (5 s)")
            } else if self.size >= self.output_bytes {
                Some("output budget (200 matches or the byte cap)")
            } else {
                None
            };
            if let Some(why) = why {
                self.halt(why, &label, 0);
            }
            if self.stop.is_some() {
                if depth == 0 {
                    self.unsearched = names[at..]
                        .iter()
                        .map(|(_, entry)| label_of(entry))
                        .collect();
                }
                return Ok(());
            }
            self.entries_left -= 1;
            let Ok(child) = openat(
                folder,
                OsStr::from_bytes(name),
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            ) else {
                continue;
            };
            let stat = fstat(&child)?;
            match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory => self.scan_dir(&child, &label, depth + 1)?,
                FileType::RegularFile => self.scan_file(&child, &label)?,
                _ => {}
            }
            if self.stop.is_some() && depth == 0 {
                // This entry was only partly searched; it and the rest remain.
                self.unsearched = names[at..]
                    .iter()
                    .map(|(_, entry)| label_of(entry))
                    .collect();
                return Ok(());
            }
        }
        Ok(())
    }
}

/// The cut-short line: why the scan stopped, what it did not reach and one call that continues.
fn incomplete(
    (why, label, line): &(&str, String, usize),
    unsearched: &[String],
    raw: &str,
) -> String {
    let place = match line {
        0 => label.clone(),
        line => format!("{label} line {line}"),
    };
    let mut text =
        format!("Search incomplete: stopped at its {why} in {place}, so more matches may exist.");
    if !unsearched.is_empty() {
        text.push_str(&format!(
            " Not searched or only partly: {}{}.",
            unsearched[..unsearched.len().min(8)].join(", "),
            if unsearched.len() > 8 { ", ..." } else { "" }
        ));
    }
    let next = if why.starts_with("output") {
        match unsearched.get(1) {
            Some(after) => format!(
                "narrow with path or file_glob, use find=true for the best-matching blocks, or search path \"{after}\" next"
            ),
            None => "narrow with path or file_glob, or use find=true for the best-matching blocks"
                .to_owned(),
        }
    } else if let Some(first) = unsearched.first() {
        format!("the same file_search with path \"{first}\"")
    } else if *line > 0 {
        format!("file_read {{\"path\":\"{label}\",\"offset\":{line}}} to read on from there")
    } else {
        format!("narrow path below {raw} or add file_glob")
    };
    text.push_str(&format!(" Next: {next}."));
    text
}

fn search(
    roots: &Roots,
    directory: &OwnedFd,
    leaf: &OsStr,
    args: &Map<String, Value>,
    raw: &str,
    checkout_top: bool,
    sent: Option<&Value>,
    scan_limited: &mut bool,
) -> Outcome<Written> {
    // A null option counts as absent, so callers that forward unset fields are not refused.
    let text = |key: &str| match args.get(key) {
        None | Some(Value::Null) => Some(""),
        Some(value) => value.as_str().filter(|text| {
            let most = if key == "query" {
                MAX_QUERY
            } else if args.get("names_only") == Some(&json!(true)) {
                MAX_LIST_PATTERN
            } else {
                MAX_GLOB
            };
            text.chars().count() <= most
        }),
    };
    if args.get("names_only") == Some(&json!(true)) && text("file_glob").is_none() {
        return Err(rejected(&format!(
            "invalid file pattern: text up to {MAX_LIST_PATTERN} characters"
        )));
    }
    let flag = |key: &str| match args.get(key) {
        None | Some(Value::Null) => Some(false),
        Some(value) => value.as_bool(),
    };
    let (
        Some(query),
        Some(regex),
        Some(comments_only),
        Some(file_glob),
        Some(names_only),
        Some(find),
    ) = (
        text("query"),
        flag("regex"),
        flag("comments_only"),
        text("file_glob"),
        flag("names_only"),
        flag("find"),
    )
    else {
        // #449: name each wrong option and why, so the next call is the corrected one.
        let kind = |value: &Value| match value {
            Value::String(_) => "text",
            Value::Array(_) => "a list",
            Value::Object(_) => "an object",
            Value::Number(_) => "a number",
            Value::Bool(_) => "true or false",
            Value::Null => "null",
        };
        let bad = ["query", "file_glob"]
            .into_iter()
            .filter(|key| text(key).is_none())
            .map(|key| match args.get(key) {
                Some(Value::String(long)) => format!(
                    "{key} is {} characters, at most {} (search for fewer alternatives per call)",
                    long.chars().count(),
                    if key == "query" { MAX_QUERY } else { MAX_GLOB }
                ),
                Some(other) => format!("{key} must be text, not {}", kind(other)),
                None => format!("{key} must be text"),
            })
            .chain(
                ["regex", "comments_only", "names_only", "find"]
                    .into_iter()
                    .filter(|key| flag(key).is_none())
                    .map(|key| format!("{key} must be true or false")),
            )
            .collect::<Vec<_>>()
            .join("; ");
        return Err(rejected(&format!("invalid search options: {bad}")));
    };
    // Agents write `a|b` meaning alternation and forget `regex`; a literal pipe search is rare.
    let regex = regex || query.contains('|');
    // file_list with a pattern arrives here as a name-only walk (see the dispatch).
    if names_only && (file_glob.is_empty() || !query.is_empty()) {
        return Err(rejected("invalid file pattern"));
    }
    if find && (query.is_empty() || regex || comments_only || names_only) {
        return Err(rejected(
            "find needs a plain-language query and no regex or comments_only",
        ));
    }
    if query.is_empty() && !comments_only && !names_only {
        return Err(rejected("query must not be empty: pass the text to find as query (file_list with pattern finds files by name)"));
    }
    if file_glob.contains(['\\', '\0']) {
        return Err(rejected("invalid file glob"));
    }
    if brace_expanded(file_glob).len() > MAX_ALTERNATIVES {
        return Err(rejected(&format!(
            "the braces name more than {MAX_ALTERNATIVES} patterns; nothing was listed or searched, use fewer"
        )));
    }
    let full_lines = flag("full_lines")
        .ok_or_else(|| rejected("invalid search options: full_lines (flags true or false)"))?;
    let target = open_at(
        directory,
        leaf,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK,
    )?;
    if find {
        let limits = find::Limits::from_value(args.get("find_limits")).map_err(rejected)?;
        let (text, limited) = lookup(target, raw, query, checkout_top, limits)?;
        *scan_limited = limited;
        return Ok(Written::Text(text));
    }
    let (output_bytes, line_bytes) = search_limits(sent, &roots.context_config)?;
    let mut search = Search {
        query,
        regex,
        comments_only,
        file_glob,
        root: if raw == "." { "" } else { raw },
        names_only,
        output_bytes,
        line_bytes,
        found: Vec::new(),
        size: 0,
        entries_left: 10_000,
        bytes_left: (48 * LIMIT) as i64,
        deadline: Instant::now() + SEARCH_TIME,
        limited: false,
        checkout_top,
        find: false,
        blocks: Vec::new(),
        skip_large: false,
        skipped: Vec::new(),
        stop: None,
        unsearched: Vec::new(),
        full_lines,
        label_lens: Vec::new(),
    };
    match FileType::from_raw_mode(fstat(&target)?.st_mode) {
        FileType::RegularFile => search.scan_file(&target, raw)?,
        FileType::Directory => {
            if query.is_empty() && !names_only {
                return Err(rejected("a query is required for directory search"));
            }
            let prefix = if raw == "." { "" } else { raw };
            search.skip_large = true;
            search.scan_dir(&target, prefix, 0)?;
        }
        _ => return Err(rejected("search path must be a regular file or directory")),
    }
    *scan_limited = search.limited;
    if !names_only {
        search.found = match grouped(&search.found, &search.label_lens) {
            text if text.is_empty() => Vec::new(),
            text => vec![text],
        };
    }
    let skipped = match search.skipped.len() {
        0 => String::new(),
        count => format!(
            "\nNot searched ({count} binary or over 4 MiB): {}{}",
            search.skipped[..count.min(5)].join(", "),
            if count > 5 { ", ..." } else { "" }
        ),
    };
    if let Some(stop) = &search.stop {
        // An empty page alone reads as "no matches"; say first that the search is incomplete.
        let incomplete = incomplete(stop, &search.unsearched, raw);
        return Ok(Written::Text(match search.found.is_empty() {
            true => format!("{incomplete}{skipped}"),
            false => format!("{}\n{incomplete}{skipped}", search.found.join("\n")),
        }));
    }
    if search.found.is_empty() && !skipped.is_empty() {
        return Ok(Written::Text(format!("No matches.{skipped}")));
    }
    Ok(Written::Text(format!(
        "{}{skipped}",
        search.found.join("\n")
    )))
}

#[cfg(test)]
mod tests;
