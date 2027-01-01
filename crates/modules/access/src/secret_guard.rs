//! The secret guard: a fixed, deterministic check (no model) for secrets in what a person
//! sends an agent, and the mask put over secrets in an agent's reply. Doc: docs/secret-guard.md.
//!
//! What a person sends (chat box, form answers, the website widget, outside agents' messages
//! and attached text files) is refused while it holds a match. Where the level allows it, the
//! person may send it anyway in two steps: the first `Send anyway` answers with a second
//! warning, the second sends the text as an ordinary message. An agent's reply has every
//! match replaced by [`MASK`] before it is shown or saved; there is no override.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::borrow::Cow;
use std::collections::BTreeMap;

/// What a masked secret reads as.
pub const MASK: &str = "[hidden secret]";
/// The `secret_override` a client sends after the first warning.
pub const OVERRIDE_FIRST: &str = "first";
/// The `secret_override` a client sends after the second warning.
pub const OVERRIDE_CONFIRMED: &str = "confirmed";
/// The built-in levels the Send anyway switch is set for.
pub const LEVELS: [&str; 3] = ["operator", "member", "visitor"];

/// Every check, as the Message Review page lists it: a name and the exact rule.
pub const PATTERNS: &[(&str, &str)] = &[
    ("Private key", "a line `-----BEGIN ... PRIVATE KEY-----`"),
    ("AWS access key", "`AKIA` or `ASIA` and 16 capital letters or digits"),
    ("GitHub token", "`ghp_`, `gho_`, `ghu_`, `ghs_` or `ghr_` and 36 or more letters or digits, or `github_pat_` and 22 or more letters, digits or `_`"),
    ("GitLab token", "`glpat-` and 20 or more letters, digits, `-` or `_`"),
    ("Slack token", "`xoxb-`, `xoxp-`, `xoxa-`, `xoxr-` or `xoxs-` and 10 or more letters, digits or `-`"),
    ("Stripe key", "`sk_live_`, `sk_test_`, `rk_live_` or `rk_test_` and 16 or more letters or digits"),
    ("AI provider key", "`sk-` and 20 or more letters, digits, `-` or `_`"),
    ("Google API key", "`AIza` and 35 letters, digits, `-` or `_`"),
    ("Web token (JWT)", "three dot-separated parts of 10 or more letters, digits, `-` or `_`, the first two starting `eyJ`"),
    ("Password in a link", "a link `scheme://name:password@host`"),
    ("Password or key written out", "`password`, `passwd`, `pwd`, `secret`, `api_key`, `apikey`, `api-key`, `access_token` or `token`, (a closing quote may follow it), then `:` or `=`, then 8 or more characters without a space; closing `)`, `]`, `}`, `>`, `,`, `;` or `.` at its end not counted; not a value that starts with `<`, `$`, `{`, `[`, `your`, `process.env`, `os.` or `env.`, is a name followed by `(`, is `undefined`, or is a dotted path of letters, digits, `_` and `.`, or a name without digits, whose last part contains one of the key words"),
];

/// One match: which check found it and where (byte offsets).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finding {
    pub label: &'static str,
    pub start: usize,
    pub end: usize,
}

/// An agent's guard settings (`secret_guard` in its Identity record). Absent: the guard on
/// and Send anyway allowed for every level.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// The owner's switch for the whole guard; off checks nothing and masks nothing.
    #[serde(default = "on")]
    pub enabled: bool,
    /// Per built-in level: whether a person there may send a match anyway.
    #[serde(default)]
    pub send_anyway: BTreeMap<String, bool>,
}

fn on() -> bool {
    true
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            send_anyway: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// The settings an agent record holds; a missing or unreadable value is the default.
    #[must_use]
    pub fn from_metadata(metadata: &Value) -> Self {
        serde_json::from_value(metadata["secret_guard"].clone()).unwrap_or_default()
    }

    /// Checked settings from an Identity update.
    pub fn parse(value: &Value) -> anyhow::Result<Self> {
        let settings: Self = serde_json::from_value(value.clone())?;
        if settings
            .send_anyway
            .keys()
            .any(|level| !LEVELS.contains(&level.as_str()))
        {
            anyhow::bail!("send_anyway names a level other than operator, member or visitor");
        }
        Ok(settings)
    }

    /// Whether a person at built-in level `role` may send a match anyway (default yes).
    #[must_use]
    pub fn may_send_anyway(&self, role: &str) -> bool {
        self.send_anyway.get(role).copied().unwrap_or(true)
    }

    /// Every level's resolved switch, for the settings page.
    #[must_use]
    pub fn to_value(&self) -> Value {
        let levels: BTreeMap<&str, bool> = LEVELS
            .iter()
            .map(|level| (*level, self.may_send_anyway(level)))
            .collect();
        json!({"enabled":self.enabled,"send_anyway":levels,
            "patterns":PATTERNS.iter().map(|(name, rule)| json!({"name":name,"rule":rule})).collect::<Vec<_>>()})
    }
}

/// What the guard answers a person's text.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Nothing found, the guard is off, or the person confirmed twice.
    Send,
    /// Refused; `step` 1 or 2, and whether `Send anyway` is offered.
    Refuse {
        step: u8,
        send_anyway: bool,
        found: Vec<&'static str>,
    },
}

/// The verdict on `texts` (a message and its attached text files) for a person at level
/// `role` who sent `override_value` (`secret_override`), if any.
#[must_use]
pub fn admit<'a>(
    settings: &Settings,
    role: &str,
    texts: impl IntoIterator<Item = &'a str>,
    override_value: Option<&str>,
) -> Verdict {
    if !settings.enabled {
        return Verdict::Send;
    }
    let mut found: Vec<&'static str> = Vec::new();
    for text in texts {
        for finding in find(text) {
            if !found.contains(&finding.label) {
                found.push(finding.label);
            }
        }
    }
    if found.is_empty() {
        return Verdict::Send;
    }
    let send_anyway = settings.may_send_anyway(role);
    match override_value {
        Some(OVERRIDE_CONFIRMED) if send_anyway => Verdict::Send,
        Some(OVERRIDE_FIRST) if send_anyway => Verdict::Refuse {
            step: 2,
            send_anyway,
            found,
        },
        _ => Verdict::Refuse {
            step: 1,
            send_anyway,
            found,
        },
    }
}

/// The refusal text and its machine-readable part (`secret_guard`) for a refused verdict.
#[must_use]
pub fn refusal(step: u8, send_anyway: bool, found: &[&str]) -> (String, Value) {
    let names = found.join(", ");
    let text = match (step, send_anyway) {
        (2, _) => format!(
            "{STEP_TWO}{names} stays in the agent's context and in this chat's history as \
             ordinary text. Send anyway to send it."
        ),
        (_, true) => format!(
            "{STEP_ONE}{names}). Never paste secrets in the chat; if the agent offers a box for \
             credentials, use that. {OFFERED}"
        ),
        _ => format!(
            "{STEP_ONE}{names}). Never paste secrets in the chat; if the agent offers a box for \
             credentials, use that. Remove it and send again."
        ),
    };
    let next = match (step, send_anyway) {
        (_, false) => Value::Null,
        (2, true) => json!(OVERRIDE_CONFIRMED),
        _ => json!(OVERRIDE_FIRST),
    };
    let detail = json!({"step":step,"send_anyway":send_anyway,"found":found,"next_override":next});
    (text, detail)
}

/// The machine-readable part of a refusal text [`refusal`] wrote, or `None` for any other
/// text: what a route adds as `secret_guard` so the page can offer Send anyway.
#[must_use]
pub fn detail_of(text: &str) -> Option<Value> {
    let found = |text: &str| -> Vec<String> {
        text.strip_prefix(STEP_ONE)
            .and_then(|rest| rest.split_once("). Never paste"))
            .map(|(names, _)| names.split(", ").map(str::to_owned).collect())
            .unwrap_or_default()
    };
    let (step, next) = if text.starts_with(STEP_TWO) {
        let names = text[STEP_TWO.len()..]
            .split_once(" stays in")
            .map_or_else(Vec::new, |(names, _)| {
                names.split(", ").map(str::to_owned).collect()
            });
        return Some(
            json!({"step":2,"send_anyway":true,"found":names,"next_override":OVERRIDE_CONFIRMED}),
        );
    } else if text.starts_with(STEP_ONE) && text.ends_with(OFFERED) {
        (1, json!(OVERRIDE_FIRST))
    } else if text.starts_with(STEP_ONE) {
        (1, Value::Null)
    } else {
        return None;
    };
    Some(
        json!({"step":step,"send_anyway":!next.is_null(),"found":found(text),"next_override":next}),
    )
}

const STEP_ONE: &str = "Not sent: this looks like it contains a secret (";
const STEP_TWO: &str = "Are you sure? If you send it, the ";
const OFFERED: &str = "Send anyway if it is not a secret.";

/// `text` with every match replaced by [`MASK`]; borrowed when nothing matched.
#[must_use]
pub fn mask(text: &str) -> Cow<'_, str> {
    let findings = find(text);
    if findings.is_empty() {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for finding in findings {
        if finding.start < at {
            continue;
        }
        out.push_str(&text[at..finding.start]);
        out.push_str(MASK);
        at = finding.end;
    }
    out.push_str(&text[at..]);
    Cow::Owned(out)
}

/// Every match in `text`, in order and without overlaps.
#[must_use]
pub fn find(text: &str) -> Vec<Finding> {
    let mut found = Vec::new();
    private_keys(text, &mut found);
    for (start, end) in words(text, |c| c.is_whitespace() || "\"'`<>()[]{},;".contains(c)) {
        let word = &text[start..end];
        if let Some(at) = link_password(word) {
            found.push(Finding {
                label: "Password in a link",
                start: start + at.0,
                end: start + at.1,
            });
        }
    }
    for (start, end) in words(text, |c| {
        c.is_whitespace() || "\"'`<>()[]{},;=:/".contains(c)
    }) {
        // A key may sit in markdown (`**key**`): it starts at the first letter or digit.
        let word = &text[start..end];
        let lead = word.len()
            - word
                .trim_start_matches(|c: char| !c.is_ascii_alphanumeric())
                .len();
        if let Some((label, len)) = token(&word[lead..]) {
            let start = start + lead;
            found.push(Finding {
                label,
                start,
                end: start + len,
            });
        }
    }
    written_out(text, &mut found);
    found.sort_by_key(|finding| (finding.start, std::cmp::Reverse(finding.end)));
    let mut kept: Vec<Finding> = Vec::with_capacity(found.len());
    for finding in found {
        match kept.last_mut() {
            Some(last) if finding.start < last.end => last.end = last.end.max(finding.end),
            _ => kept.push(finding),
        }
    }
    kept
}

/// Byte ranges of the runs of `text` between separators.
fn words(text: &str, separator: impl Fn(char) -> bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (at, c) in text.char_indices() {
        if separator(c) {
            if let Some(begin) = start.take() {
                out.push((begin, at));
            }
        } else if start.is_none() {
            start = Some(at);
        }
    }
    if let Some(begin) = start {
        out.push((begin, text.len()));
    }
    out
}

fn alnum_or(rest: &str, extra: &[u8]) -> bool {
    rest.bytes()
        .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
}

/// How many leading bytes of `rest` are letters, digits or one of `extra`.
fn run(rest: &str, extra: &[u8]) -> usize {
    rest.bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || extra.contains(b))
        .count()
}

/// The check `word` matches at its start, by prefix and the run of allowed characters after
/// it, and the match's length. Whatever follows the run (a full stop, `**`) is not part of it.
fn token(word: &str) -> Option<(&'static str, usize)> {
    let after = |prefixes: &[&str]| {
        prefixes
            .iter()
            .find_map(|p| word.strip_prefix(p).map(|rest| (p.len(), rest)))
    };
    let at_least = |label, prefix: usize, rest: &str, extra: &[u8], min: usize| {
        let n = run(rest, extra);
        (n >= min).then_some((label, prefix + n))
    };
    if let Some((p, rest)) = after(&["AKIA", "ASIA"]) {
        let n = rest
            .bytes()
            .take_while(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            .count();
        if n >= 16 {
            return Some(("AWS access key", p + n));
        }
    }
    if let Some((p, rest)) = after(&["ghp_", "gho_", "ghu_", "ghs_", "ghr_"]) {
        return at_least("GitHub token", p, rest, b"", 36);
    }
    if let Some((p, rest)) = after(&["github_pat_"]) {
        return at_least("GitHub token", p, rest, b"_", 22);
    }
    if let Some((p, rest)) = after(&["glpat-"]) {
        return at_least("GitLab token", p, rest, b"-_", 20);
    }
    if let Some((p, rest)) = after(&["xoxb-", "xoxp-", "xoxa-", "xoxr-", "xoxs-"]) {
        return at_least("Slack token", p, rest, b"-", 10);
    }
    if let Some((p, rest)) = after(&["sk_live_", "sk_test_", "rk_live_", "rk_test_"]) {
        return at_least("Stripe key", p, rest, b"", 16);
    }
    if let Some((p, rest)) = after(&["sk-"]) {
        return at_least("AI provider key", p, rest, b"-_", 20);
    }
    if let Some((p, rest)) = after(&["AIza"]) {
        // Exactly 35: the run is the longest, so no allowed character follows it.
        return (run(rest, b"-_") == 35).then_some(("Google API key", p + 35));
    }
    jwt(word).map(|len| ("Web token (JWT)", len))
}

/// The length of a `eyJ….eyJ….part` web token at the start of `word`.
fn jwt(word: &str) -> Option<usize> {
    let mut at = 0;
    for part in 0..3 {
        let rest = &word[at..];
        let n = run(rest, b"-_");
        if n < 10 || (part < 2 && !rest.starts_with("eyJ")) {
            return None;
        }
        at += n;
        if part < 2 {
            if word.as_bytes().get(at) != Some(&b'.') {
                return None;
            }
            at += 1;
        }
    }
    Some(at)
}

/// The password's byte range in a `scheme://name:password@host` word.
fn link_password(word: &str) -> Option<(usize, usize)> {
    let scheme_end = word.find("://")?;
    let scheme = &word[..scheme_end];
    if scheme.is_empty()
        || !scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        || !alnum_or(scheme, b"+.-")
    {
        return None;
    }
    let authority_start = scheme_end + 3;
    let rest = &word[authority_start..];
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    let at = authority.rfind('@')?;
    let userinfo = &authority[..at];
    let colon = userinfo.find(':')?;
    (colon > 0 && colon + 1 < userinfo.len())
        .then(|| (authority_start + colon + 1, authority_start + at))
}

fn private_keys(text: &str, found: &mut Vec<Finding>) {
    let mut from = 0;
    while let Some(begin) = text[from..].find("-----BEGIN ").map(|at| from + at) {
        let line_end = text[begin..].find('\n').map_or(text.len(), |at| begin + at);
        let header = &text[begin..line_end];
        if header.contains("PRIVATE KEY-----") {
            let end = text[line_end..]
                .find("-----END ")
                .and_then(|at| {
                    let tail = line_end + at;
                    text[tail..]
                        .find("-----\n")
                        .map(|close| tail + close + 5)
                        .or_else(|| {
                            text[tail + 9..]
                                .find("-----")
                                .map(|close| tail + 9 + close + 5)
                        })
                })
                .unwrap_or(text.len());
            found.push(Finding {
                label: "Private key",
                start: begin,
                end,
            });
            from = end;
        } else {
            from = line_end;
        }
    }
}

const WRITTEN_KEYS: [&str; 9] = [
    "access_token",
    "password",
    "passwd",
    "api_key",
    "api-key",
    "apikey",
    "secret",
    "token",
    "pwd",
];

/// `password: value` and the like: the value's range when it has 8 or more characters.
fn written_out(text: &str, found: &mut Vec<Finding>) {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    for key in WRITTEN_KEYS {
        let mut from = 0;
        while let Some(at) = lower[from..].find(key).map(|at| from + at) {
            from = at + key.len();
            let before_ok = at == 0 || !bytes[at - 1].is_ascii_alphanumeric();
            if !before_ok {
                continue;
            }
            let mut i = at + key.len();
            // A quoted key (`"password": …`) has its closing quote here.
            if i < bytes.len() && (bytes[i] == b'"' || bytes[i] == b'\'') {
                i += 1;
            }
            while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
                i += 1;
            }
            if i >= bytes.len() || (bytes[i] != b':' && bytes[i] != b'=') {
                continue;
            }
            i += 1;
            while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'"' || bytes[i] == b'\'') {
                i += 1;
            }
            let start = i;
            while i < bytes.len()
                && !bytes[i].is_ascii_whitespace()
                && bytes[i] != b'"'
                && bytes[i] != b'\''
            {
                i += 1;
            }
            // Closing punctuation after the value is not part of it: `(password: abc)`.
            while i > start && b")]}>,;.".contains(&bytes[i - 1]) {
                i -= 1;
            }
            // `text` and its lowercase copy have the same byte offsets (ASCII-only change).
            if text[start..i].chars().count() >= 8
                && text.is_char_boundary(i)
                && !code_or_placeholder(&lower[start..i])
            {
                found.push(Finding {
                    label: "Password or key written out",
                    start,
                    end: i,
                });
            }
        }
    }
}

/// A value that is plainly code or a placeholder by its shape, not a secret: it starts with
/// `<`, `$`, `{` or `[` or a placeholder word, is a call (`z.string(`), or is a variable or
/// dotted path whose last part names a key (`req.body.password`). `value` is lowercase.
fn code_or_placeholder(value: &str) -> bool {
    let name = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '.';
    let call = value
        .find('(')
        .is_some_and(|at| at > 0 && value[..at].chars().all(name));
    // Without a dot, a name counts as a variable only when it has no digit: `password=password`
    // is code, `password: Password2024` is not.
    let path = value.chars().all(name)
        && (value.contains('.') || !value.chars().any(|c| c.is_ascii_digit()))
        && value.rsplit('.').next().is_some_and(|last| {
            last == "undefined" || WRITTEN_KEYS.iter().any(|key| last.contains(key))
        });
    value.starts_with(['<', '$', '{', '['])
        || ["your", "process.env", "os.", "env."]
            .iter()
            .any(|start| value.starts_with(start))
        || call
        || path
}

#[cfg(test)]
mod tests {
    use super::*;

    // Fixtures are built at run time so no source line looks like a real credential.
    fn github() -> String {
        format!("{}_{}", "ghp", "a1B2".repeat(9))
    }

    #[test]
    fn finds_each_kind() {
        let cases = [
            (github(), "GitHub token"),
            (
                format!("{}{}", "AKIA", "ABCDEFGHIJKLMNOP"),
                "AWS access key",
            ),
            (format!("{}-{}", "glpat", "x".repeat(20)), "GitLab token"),
            (format!("{}-{}", "xoxb", "1234567890ab"), "Slack token"),
            (format!("{}_live_{}", "sk", "a".repeat(24)), "Stripe key"),
            (format!("{}-{}", "sk", "proj_".repeat(5)), "AI provider key"),
            (format!("{}{}", "AIza", "b".repeat(35)), "Google API key"),
            (
                format!("{}.{}.{}", "eyJhbGciOiJI", "eyJzdWIiOiIx", "signaturepart"),
                "Web token (JWT)",
            ),
        ];
        for (secret, label) in cases {
            let text = format!("here: {secret} thanks");
            let found = find(&text);
            assert_eq!(found.len(), 1, "{label}");
            assert_eq!(found[0].label, label);
            assert_eq!(&text[found[0].start..found[0].end], secret);
        }
    }

    #[test]
    fn finds_links_keys_and_written_passwords() {
        let link = format!(
            "see {}{}{}:{}@db.example.test/x",
            "postgres", "://", "app", "hunter22"
        );
        let found = find(&link);
        assert_eq!(found[0].label, "Password in a link");
        assert_eq!(&link[found[0].start..found[0].end], "hunter22");
        let marker = "PRIVATE KEY-----";
        let key = format!(
            "{} RSA {marker}\nabc\n-----END RSA {marker}\nafter",
            "-----BEGIN"
        );
        assert_eq!(mask(&key), format!("{MASK}\nafter"));
        let written = format!("my {} = {}", "Password", "correct-horse");
        assert_eq!(mask(&written), format!("my Password = {MASK}"));
    }

    #[test]
    fn leaves_ordinary_text_alone() {
        for text in [
            "The password is short: no",
            "token: abc",
            "sk-short",
            "Visit https://example.test/a:b@c later",
            "ghp_ alone",
            "Ask me about my secret: plans",
            "a.b.c and eyJ.eyJ.x",
        ] {
            assert!(find(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn a_key_ends_where_its_characters_end() {
        let key = github();
        for text in [
            format!("My GitHub token is {key}."),
            format!("**{key}**"),
            format!("({key})!"),
        ] {
            let found = find(&text);
            assert_eq!(found.len(), 1, "{text}");
            assert_eq!(&text[found[0].start..found[0].end], key, "{text}");
        }
        let part = |tail: &str| format!("{}{}{}", "ey", "J", tail.repeat(3));
        let jwt = format!("{}.{}.{}", part("abcd"), part("wxyz"), "q1w2".repeat(3));
        let text = format!("use {jwt}.");
        let found = find(&text);
        assert_eq!(&text[found[0].start..found[0].end], jwt);
        let quoted = format!("{{\"{}{}\": \"{}\"}}", "pass", "word", "hunter".repeat(3));
        assert_eq!(find(&quoted).len(), 1, "{quoted}");
    }

    #[test]
    fn a_symbol_inside_a_password_does_not_exempt_it() {
        let key = format!("{}{}", "pass", "word");
        let plain = format!("{key}: {}{}", "Pass", "word2024");
        assert_eq!(find(&plain).len(), 1, "{plain}");
        for (value, shown) in [
            (format!("{}{}", "Tr0ub4dor$", "3xyz"), None),
            (format!("{})", "hunter".repeat(2)), Some("hunter".repeat(2))),
        ] {
            let text = format!("log in as sam ({key}: {value}");
            let found = find(&text);
            assert_eq!(found.len(), 1, "{text}");
            let expected = shown.unwrap_or(value);
            assert_eq!(&text[found[0].start..found[0].end], expected);
        }
    }

    #[test]
    fn code_and_placeholders_are_not_written_out_secrets() {
        for (key, sep, value) in [
            ("pass", " = ", "os.getenv(\"DB\")"),
            ("tok", ": ", "z.string()"),
            ("tok", " = \"", "<your-value>\""),
            ("api_", " = ", "process.env.API"),
            ("sec", ": ", "${SOME_VALUE}"),
            ("pass", ": ", "your-value-here"),
            ("tok", " = ", "localStorage.token;"),
            ("pass", ": ", "req.body.password,"),
            ("pass", "=", "password,"),
            ("sec", ": ", "config.jwtSecret"),
        ] {
            let key = match key {
                "pass" => format!("{key}word"),
                "tok" => format!("{key}en"),
                "api_" => format!("{key}key"),
                _ => format!("{key}ret"),
            };
            let text = format!("{key}{sep}{value}");
            assert!(find(&text).is_empty(), "{text}");
        }
    }

    #[test]
    fn two_steps_then_ordinary_text() {
        let settings = Settings::default();
        let text = format!("token is {}", github());
        let one = admit(&settings, "visitor", [text.as_str()], None);
        assert!(matches!(
            one,
            Verdict::Refuse {
                step: 1,
                send_anyway: true,
                ..
            }
        ));
        let two = admit(&settings, "visitor", [text.as_str()], Some(OVERRIDE_FIRST));
        assert!(matches!(two, Verdict::Refuse { step: 2, .. }));
        assert_eq!(
            admit(
                &settings,
                "visitor",
                [text.as_str()],
                Some(OVERRIDE_CONFIRMED)
            ),
            Verdict::Send
        );
        // A level without Send anyway stays refused whatever the client sends.
        let strict = Settings::parse(&json!({"send_anyway":{"visitor":false}})).unwrap();
        assert!(matches!(
            admit(
                &strict,
                "visitor",
                [text.as_str()],
                Some(OVERRIDE_CONFIRMED)
            ),
            Verdict::Refuse {
                step: 1,
                send_anyway: false,
                ..
            }
        ));
        assert!(strict.may_send_anyway("member"));
        // The owner's switch turns the guard off.
        let off = Settings::parse(&json!({"enabled":false})).unwrap();
        assert_eq!(admit(&off, "visitor", [text.as_str()], None), Verdict::Send);
        assert!(Settings::parse(&json!({"send_anyway":{"owner":true}})).is_err());
        assert_eq!(Settings::from_metadata(&json!({})), Settings::default());
        // Each refusal text gives back its own detail.
        for (step, anyway) in [(1, true), (1, false), (2, true)] {
            let (text, detail) = refusal(step, anyway, &["GitHub token", "Web token (JWT)"]);
            assert_eq!(detail_of(&text), Some(detail), "{text}");
        }
        assert_eq!(detail_of("Run queue is full"), None);
    }
}
