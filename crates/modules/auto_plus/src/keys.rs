//! The keys that decide "the same step" and "the same error", and how alike two scripts or
//! two commands are. The control project's replay script mirrors these rules; `vectors.json`
//! holds the cases both must agree on.

use serde_json::Value;
use sha2::{Digest, Sha256};

/// Longest step key.
const MAX_STEP: usize = 200;
/// Longest normalized command in a step key.
const MAX_COMMAND: usize = 120;
/// Longest error line kept before it is normalized and hashed.
const MAX_LINE: usize = 240;
/// Most line or word hashes a stored signature keeps (the failing step's).
pub const SIGNATURE: usize = 16;
/// Most line or word hashes a success's signature keeps.
pub const SUCCESS_SIGNATURE: usize = 64;
/// Tools whose output is a command's standard output and error in one text.
const COMMAND_TOOLS: &[&str] = &[
    "shell",
    "python",
    "sandbox_shell",
    "sandbox_python",
    "ssh_run_command",
];
/// Tools that run a shell command line, where a pipe can hide a failure.
const SHELL_TOOLS: &[&str] = &["shell", "sandbox_shell", "ssh_run_command"];
/// Lines that show a command failed even when the last command of its pipeline succeeded.
const FAILURE_SUMMARIES: &[&str] = &[
    "test result: FAILED",
    "FAILED (failures=",
    "FAILED (errors=",
    "Traceback (most recent call last)",
    "error[E",
];
/// Marks of an error line in other command output, used when the compiler, test and
/// traceback rules found none.
const ERROR_MARKS: &[&str] = &[
    "error:",
    "Error:",
    "ERROR",
    "fatal:",
    "FATAL",
    "Exception:",
    "panic:",
];
/// Words whose zero count ("0 failed", "errors: 0") marks a line as a passing summary.
const COUNTED_WORDS: &[&str] = &["failed", "failures", "errors", "error"];
/// Units of a duration, longest first so `ms` is never read as `m`.
const UNITS: &[&str] = &[
    "seconds", "minutes", "secs", "mins", "sec", "min", "ms", "us", "ns", "s", "m", "h",
];
/// Starts of temporary paths.
const TEMPORARY: &[&str] = &["/tmp/", "/var/folders/", "/private/var/", "/dev/shm/"];

/// What makes two failures "the same error": `key`, from the line with only what changes
/// between identical runs removed, and `exact`, from the line as it was. Two failures with one
/// key and different `exact` are a near repeat. `class` names the kind of error without its
/// text (a compiler error code, an exception's name, a failed test), for the measurements.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorLine {
    pub key: String,
    pub exact: String,
    pub class: String,
}

/// `tool|action|target`, cut to 200 characters: what a retry of the same step repeats. `tool`
/// is the tool the call is judged as (a `file_edit` that only locates is a `file_read`).
pub fn step_key(tool: &str, args: &Value) -> String {
    let action = args["action"].as_str().unwrap_or_default();
    cut(&format!("{tool}|{action}|{}", target(args)), MAX_STEP)
}

/// The tool of a step key.
pub fn tool_of(step: &str) -> &str {
    step.split('|').next().unwrap_or_default()
}

/// The step key of a build job's end, as the Broker chip files the job: `job|check|<check>`
/// for a check, `job|build|` otherwise. A failed check keeps one key across the runs that
/// start, detach and report it.
pub fn job_step_key(args: &Value) -> String {
    if args["action"] == "check" {
        let check = args["check"].as_str().unwrap_or("check");
        cut(&format!("job|check|{check}"), MAX_STEP)
    } else {
        "job|build|".to_owned()
    }
}

/// The error of a failed call: `None` when it has no error line, or for a file that was not
/// found (looking for a file in two places is not the same error twice). A missed file edit
/// is its kind and its file: its text quotes the closest line, which differs at every miss.
pub fn error_of(
    tool: &str,
    action: &str,
    kind: &str,
    args: &Value,
    result: &Value,
) -> Option<ErrorLine> {
    if kind == "not_found" {
        return None;
    }
    let line = if tool == "file_edit" && !kind.is_empty() {
        format!("{kind} {}", target(args))
    } else if COMMAND_TOOLS.contains(&tool) {
        command_error_line(result["output"].as_str().unwrap_or_default())?
    } else {
        message(result)?
    };
    Some(error_line(tool, action, kind, &line))
}

/// The error of a failed build job: its first failing test and its failure line, as the
/// broker reports them.
pub fn job_error_of(output: &Value) -> Option<ErrorLine> {
    let test = output["failing_tests"]
        .as_array()
        .and_then(|tests| tests.first())
        .and_then(|test| test.as_str().or_else(|| test["name"].as_str()))
        .map(str::trim)
        .filter(|test| !test.is_empty());
    let failure = output["failure_line"]
        .as_str()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let line = match (test, failure) {
        (Some(test), Some(failure)) => format!("{test} | {failure}"),
        (Some(only), None) | (None, Some(only)) => only.to_owned(),
        (None, None) => return None,
    };
    Some(error_line("job", "job", "job_failed", &line))
}

/// The keys of `line` for a failure of `tool`.
fn error_line(tool: &str, action: &str, kind: &str, line: &str) -> ErrorLine {
    let raw = cut(line.trim(), MAX_LINE);
    let normalized = normalize(&raw);
    ErrorLine {
        key: hash(&format!("{tool}|{action}|{kind}|{normalized}"))[..16].to_owned(),
        exact: hash(&format!("{tool}|{action}|{kind}|{raw}"))[..16].to_owned(),
        class: class(kind, &raw),
    }
}

/// The failure text of a result that is not command output: `message`, `error` or a text
/// `output`, else the `error` or `message` of an object `output`, else those of the step a
/// script stopped on; its first line with text.
fn message(result: &Value) -> Option<String> {
    let pick = |value: &Value| {
        ["message", "error", "output"]
            .iter()
            .find_map(|field| value[*field].as_str())
            .or_else(|| value["output"]["error"].as_str())
            .or_else(|| value["output"]["message"].as_str())
            .map(str::to_owned)
    };
    let stopped = || {
        let at = usize::try_from(result["output"]["stopped_at_step"].as_u64()?).ok()?;
        let steps = result["output"]["steps"].as_array()?;
        pick(&steps.get(at.checked_sub(1)?)?["result"])
    };
    let text = pick(result).or_else(stopped)?;
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

/// The error line of command output: a compiler or clippy diagnostic (never cargo's closing
/// summary), with the file it names; else a failed test or a panic; else a Python traceback's
/// exception line; else the first line with another error mark. A line of a passing summary
/// (ending in "ok", or a count of 0) never is.
pub fn command_error_line(text: &str) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        let line = line.trim();
        if diagnostic(line) {
            let at = lines[index + 1..]
                .iter()
                .take(3)
                .find_map(|next| next.trim().strip_prefix("--> "));
            return Some(match at {
                Some(at) => format!("{line} --> {}", at.trim()),
                None => line.to_owned(),
            });
        }
    }
    let failed = lines.iter().map(|line| line.trim()).find(|line| {
        (line.contains("FAILED") || line.contains("panicked at"))
            && !line.starts_with("test result:")
            && !line.starts_with("FAILED (")
            && !passing(line)
    });
    if let Some(line) = failed {
        return Some(line.to_owned());
    }
    for (index, line) in lines.iter().enumerate() {
        if line
            .trim_start()
            .starts_with("Traceback (most recent call last)")
        {
            let exception = lines[index + 1..]
                .iter()
                .find(|line| !line.trim().is_empty() && !line.starts_with(char::is_whitespace));
            if let Some(exception) = exception {
                return Some(exception.trim().to_owned());
            }
        }
    }
    lines
        .iter()
        .map(|line| line.trim())
        .find(|line| {
            !line.starts_with("warning")
                && ERROR_MARKS.iter().any(|mark| line.contains(*mark))
                && !passing(line)
        })
        .map(str::to_owned)
}

/// A compiler or clippy diagnostic line, `error: ...` or `error[E0308]: ...`, at the start or
/// after `: ` (the broker's rule), but not cargo's "could not compile" or "aborting" summary.
fn diagnostic(line: &str) -> bool {
    if line.contains("error: could not compile") || line.contains("error: aborting due to") {
        return false;
    }
    line.match_indices("error").any(|(at, _)| {
        let before = &line[..at];
        if !(before.is_empty() || before.ends_with(": ")) {
            return false;
        }
        let mut rest = &line[at + "error".len()..];
        if let Some(code) = rest.strip_prefix('[') {
            let Some(end) = code.find(']') else {
                return false;
            };
            let inner = &code[..end];
            let letters = inner.trim_end_matches(|c: char| c.is_ascii_digit());
            if letters.is_empty()
                || letters.len() == inner.len()
                || !letters.chars().all(|c| c.is_ascii_uppercase())
            {
                return false;
            }
            rest = &code[end + 1..];
        }
        rest.starts_with(": ")
    })
}

/// A line of a passing summary: it ends in "ok", or counts 0 failures or errors.
fn passing(line: &str) -> bool {
    if line.ends_with("ok") || line.ends_with("ok.") {
        return true;
    }
    COUNTED_WORDS.iter().any(|word| {
        line.starts_with(&format!("0 {word}"))
            || line.contains(&format!(" 0 {word}"))
            || line.contains(&format!("{word}: 0"))
            || line.contains(&format!("{word}=0"))
    })
}

/// `line` with only what changes between identical runs replaced: temporary paths
/// (`<tmp>`), ids (`<id>`: 12 or more hex digits with a digit among them, hyphens allowed),
/// line and column numbers (`:#`, `line #`), durations (`#s`) and numbers of 5 or more digits
/// (`#`). Test names, quoted names, file names and short numbers are kept.
pub fn normalize(line: &str) -> String {
    let words: Vec<String> = line.split_whitespace().map(normalize_word).collect();
    let mut out = String::new();
    for (index, word) in words.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        // "line 12" (Python, shells): the number after the word `line`.
        let digits = word.chars().take_while(char::is_ascii_digit).count();
        if index > 0 && words[index - 1] == "line" && digits > 0 {
            out.push('#');
            out.push_str(&word[digits..]);
        } else if number(word) && words.get(index + 1).is_some_and(|next| unit_word(next)) {
            // "1.5 seconds": a duration written as two words.
            out.push('#');
        } else {
            out.push_str(word);
        }
    }
    out
}

/// Whether `word` is a number: digits, with at most one decimal point between digits.
fn number(word: &str) -> bool {
    let mut parts = word.splitn(2, '.');
    let whole = parts.next().unwrap_or_default();
    let digits = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit());
    digits(whole) && parts.next().is_none_or(digits)
}

/// Whether `word` is a unit of a duration, maybe followed by punctuation (`seconds,`).
fn unit_word(word: &str) -> bool {
    let bare = word.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
    UNITS.contains(&bare)
}

/// One whitespace-free word of a line, normalized as [`normalize`] describes.
fn normalize_word(word: &str) -> String {
    if TEMPORARY.iter().any(|start| word.starts_with(*start)) {
        return "<tmp>".to_owned();
    }
    let chars: Vec<char> = word.chars().collect();
    let mut out = String::new();
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        let starts = index == 0 || !chars[index - 1].is_ascii_alphanumeric();
        // An id: a run of hex digits and hyphens holding 12 or more hex digits, one a digit.
        if c.is_ascii_hexdigit() && starts {
            let end = run_end(&chars, index, |c| c.is_ascii_hexdigit() || c == '-');
            let run = &chars[index..end];
            let hex = run.iter().filter(|c| c.is_ascii_hexdigit()).count();
            let bounded = end == chars.len() || !chars[end].is_ascii_alphanumeric();
            if bounded && hex >= 12 && run.iter().any(char::is_ascii_digit) {
                out.push_str("<id>");
                index = end;
                continue;
            }
        }
        // A line or column number.
        if c == ':' && chars.get(index + 1).is_some_and(char::is_ascii_digit) {
            out.push_str(":#");
            index = run_end(&chars, index + 1, |c| c.is_ascii_digit());
            continue;
        }
        if c.is_ascii_digit() && starts {
            let digits_end = run_end(&chars, index, |c| c.is_ascii_digit());
            // A decimal part belongs to a duration.
            let mut end = digits_end;
            if chars.get(end) == Some(&'.') && chars.get(end + 1).is_some_and(char::is_ascii_digit)
            {
                end = run_end(&chars, end + 1, |c| c.is_ascii_digit());
            }
            let tail: String = chars[end..].iter().collect();
            let unit = UNITS.iter().find(|unit| {
                tail.starts_with(**unit)
                    && !tail[unit.len()..]
                        .chars()
                        .next()
                        .is_some_and(|next| next.is_ascii_alphanumeric())
            });
            if let Some(unit) = unit {
                out.push('#');
                out.push_str(unit);
                index = end + unit.len();
                continue;
            }
            if digits_end - index >= 5 {
                out.push('#');
                index = digits_end;
                continue;
            }
            out.extend(&chars[index..digits_end]);
            index = digits_end;
            continue;
        }
        out.push(c);
        index += 1;
    }
    out
}

/// The end of the run of `chars` from `start` whose characters pass `keep`.
fn run_end(chars: &[char], start: usize, keep: impl Fn(char) -> bool) -> usize {
    chars[start..]
        .iter()
        .position(|c| !keep(*c))
        .map_or(chars.len(), |offset| start + offset)
}

/// The kind of an error without its text: a compiler error code, a panic, a failed test, a
/// Python exception's name, else the error kind, else `line`.
fn class(kind: &str, line: &str) -> String {
    if let Some(at) = line.find("error[") {
        let code: String = line[at + "error[".len()..]
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        return format!("rustc:{code}");
    }
    if diagnostic(line) {
        return "diagnostic".to_owned();
    }
    if line.contains("panicked at") {
        return "panic".to_owned();
    }
    if line.contains("FAILED") || kind == "job_failed" {
        return "test_failed".to_owned();
    }
    let name: String = line
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '.')
        .collect();
    let exception = name.rsplit('.').next().unwrap_or_default();
    if line[name.len()..].starts_with(':')
        && (exception.ends_with("Error") || exception.ends_with("Exception"))
    {
        return format!("exception:{exception}");
    }
    if kind.is_empty() {
        "line".to_owned()
    } else {
        format!("kind:{kind}")
    }
}

/// Whether a call of `tool` runs a command line with a pipe, `;` or `||`: its status is then
/// the last command's, so only a failure summary in its output shows that it failed.
pub fn piped(tool: &str, args: &Value) -> bool {
    SHELL_TOOLS.contains(&tool)
        && args["command"]
            .as_str()
            .is_some_and(|command| command.contains('|') || command.contains(';'))
}

/// Whether command output holds a clear failure summary.
pub fn failure_summary(text: &str) -> bool {
    FAILURE_SUMMARIES
        .iter()
        .any(|summary| text.contains(*summary))
}

/// The hashes of a script's lines or a command's words, distinct and in order, at most
/// `max`: how [`similar`] compares a later success with a failed step. Empty for other steps.
pub fn signature(tool: &str, args: &Value, max: usize) -> Vec<u32> {
    let parts: Vec<&str> = if let Some(code) = args["code"].as_str() {
        code.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .collect()
    } else if COMMAND_TOOLS.contains(&tool) {
        args["command"]
            .as_str()
            .map(|command| command.split_whitespace().collect())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let mut hashes = Vec::new();
    for part in parts {
        if hashes.len() >= max {
            break;
        }
        let digest = Sha256::digest(part.as_bytes());
        let value = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]);
        if !hashes.contains(&value) {
            hashes.push(value);
        }
    }
    hashes
}

/// Whether a success with signature `succeeded` gets past the failed step with signature
/// `failed`: it shares more than half of the failed step's lines or words.
pub fn similar(failed: &[u32], succeeded: &[u32]) -> bool {
    let shared = failed
        .iter()
        .filter(|part| succeeded.contains(part))
        .count();
    !failed.is_empty() && 2 * shared > failed.len()
}

/// What a step works on: a path, the checks, a URL without its query, a selector, a query,
/// an MCP tool, a normalized command or a hash of Python code.
fn target(args: &Value) -> String {
    if let Some(path) = args["path"].as_str().or_else(|| args["file"].as_str()) {
        let path = path.strip_prefix("/code/").unwrap_or(path);
        return path.strip_prefix("./").unwrap_or(path).to_owned();
    }
    let mut checks: Vec<&str> = ["check", "checks"]
        .iter()
        .flat_map(|field| strings(&args[*field]))
        .collect();
    if !checks.is_empty() {
        checks.sort_unstable();
        return checks.join(",");
    }
    if let Some(url) = args["url"].as_str() {
        return url.split(['?', '#']).next().unwrap_or_default().to_owned();
    }
    for field in ["selector", "query", "tool"] {
        if let Some(value) = args[field].as_str() {
            return value.to_owned();
        }
    }
    if let Some(command) = args["command"].as_str() {
        return normalized_command(command);
    }
    if let Some(code) = args["code"].as_str() {
        return format!("code:{}", &hash(code)[..12]);
    }
    String::new()
}

/// A string, or the strings of an array.
fn strings(value: &Value) -> Vec<&str> {
    match value {
        Value::String(text) => vec![text.as_str()],
        Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

/// A command with each run of digits as `#` and its whitespace collapsed, cut to 120.
fn normalized_command(command: &str) -> String {
    let mut out = String::new();
    for word in command.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        let mut digits = false;
        for c in word.chars() {
            if c.is_ascii_digit() {
                if !digits {
                    out.push('#');
                }
                digits = true;
            } else {
                digits = false;
                out.push(c);
            }
        }
    }
    cut(&out, MAX_COMMAND)
}

fn hash(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// `text` cut to `max` characters.
pub(crate) fn cut(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}
