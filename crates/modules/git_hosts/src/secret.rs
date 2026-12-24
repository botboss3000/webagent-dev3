//! A conservative scan of lines a commit would add: private-key blocks, provider token
//! shapes, quoted secret assignments and credential-bearing URLs. It reports line numbers
//! only, never the matched value.

/// The most matches one scan reports.
pub const MAX_MATCHES: usize = 5;

/// 1-based line numbers in `text` that look like a credential.
#[must_use]
pub fn scan(text: &str) -> Vec<usize> {
    let mut lines = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if looks_secret(line) {
            lines.push(index + 1);
            if lines.len() == MAX_MATCHES {
                break;
            }
        }
    }
    lines
}

/// 1-based line numbers in `after` that are new since `before` and look like a credential.
#[must_use]
pub fn scan_added(before: &str, after: &str) -> Vec<usize> {
    let known: std::collections::BTreeSet<&str> = before.lines().collect();
    let mut lines = Vec::new();
    for (index, line) in after.lines().enumerate() {
        if known.contains(line) {
            continue;
        }
        if looks_secret(line) {
            lines.push(index + 1);
            if lines.len() == MAX_MATCHES {
                break;
            }
        }
    }
    lines
}

fn looks_secret(line: &str) -> bool {
    if line.contains("-----BEGIN ") && line.contains("PRIVATE KEY-----") {
        return true;
    }
    for (prefix, tail) in [
        ("ghp_", 20),
        ("gho_", 20),
        ("ghu_", 20),
        ("ghs_", 20),
        ("ghr_", 20),
        ("github_pat_", 20),
        ("glpat-", 20),
        ("xox", 10),
    ] {
        let mut rest = line;
        while let Some(at) = rest.find(prefix) {
            let candidate = &rest[at + prefix.len()..];
            let token: String = candidate
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
                .collect();
            if token.len() >= tail {
                return true;
            }
            rest = &rest[at + prefix.len()..];
        }
    }
    // AWS access key IDs.
    let mut rest = line;
    while let Some(at) = rest.find("AKIA") {
        let tail: String = rest[at + 4..]
            .chars()
            .take_while(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            .collect();
        if tail.len() >= 16 {
            return true;
        }
        rest = &rest[at + 4..];
    }
    // A quoted value assigned to a secret-looking name.
    let lower = line.to_ascii_lowercase();
    for name in ["password", "passwd", "secret", "token", "api_key", "apikey"] {
        let Some(at) = lower.find(name) else {
            continue;
        };
        let after = &line[at + name.len()..];
        let after = after.trim_start();
        let Some(after) = after.strip_prefix(['=', ':']) else {
            continue;
        };
        let value = after.trim_start();
        if let Some(value) = value.strip_prefix(['"', '\'']) {
            if value.len() >= 8 && !value.starts_with(['"', '\'']) {
                return true;
            }
        }
    }
    // A URL that carries a password in its authority part.
    if let Some(scheme) = line.find("://") {
        let rest = &line[scheme + 3..];
        let host_end = rest.find('/').unwrap_or(rest.len());
        let authority = &rest[..host_end];
        if let Some(at) = authority.find('@') {
            if authority[..at].contains(':') && at > 0 {
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_tokens_and_keys_are_found_without_the_value() {
        // Fixtures are assembled at compile time so the source holds no credential shape.
        let token = concat!("ghp_", "abcdefghijklmnopqrstuvwxyz");
        let aws = concat!("AK", "IAABCDEFGHIJKLMNOP");
        let text = format!("let key = \"{token}\";\nplain line\n{aws}\n");
        assert_eq!(scan(&text), vec![1, 3]);
        assert_eq!(scan("nothing here"), Vec::<usize>::new());
        assert_eq!(scan(concat!("glpat", "-abcdefghijklmnopqrst")), vec![1]);
    }

    #[test]
    fn private_keys_and_assigned_secrets_are_found() {
        assert_eq!(
            scan(concat!("-----BEGIN ", "OPENSSH PRIVATE KEY-----")),
            vec![1]
        );
        assert_eq!(
            scan(concat!("password = \"", "hunter2hunter2", "\"")),
            vec![1]
        );
        assert_eq!(scan("password = \"short\""), Vec::<usize>::new());
        assert_eq!(
            scan(concat!("https://user", ":secret123@example.com/x")),
            vec![1]
        );
        assert_eq!(scan("https://example.com/a:b@c"), Vec::<usize>::new());
    }

    #[test]
    fn at_most_five_matches_are_reported() {
        let aws = concat!("AK", "IAABCDEFGHIJKLMNOP");
        let text = format!("{aws}\n").repeat(9);
        assert_eq!(scan(&text).len(), MAX_MATCHES);
    }
}
