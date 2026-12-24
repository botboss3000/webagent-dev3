//! GitHub and GitLab access grants: the rules that decide what an agent may do with a
//! user's token, the scope shapes the access panel stores, branch patterns, credential and
//! origin policy, result text and redaction.
//!
//! Nothing here reaches the network or storage. The adapter crate in `host/`
//! (`webagent-git-hosts-host`) fetches the token, checks the caller's grants with these rules, and calls the provider.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub mod manifest;
pub mod secret;
pub mod sha1;
pub mod textdiff;

/// The tools this ability serves. A tool folder alone never enables one; the adapter's
/// handler list is the other half, and the catalog marks a folder without a handler.
pub const TOOLS: &[&str] = &[
    "gh_access",
    "gh_access_write",
    "gh_repos_read",
    "gh_checks_read",
    "gh_pr_read",
    "gh_issues_read",
    "gh_releases_read",
    "gh_pull",
    "gh_commit",
    "gh_branch_delete",
    "gh_pr_write",
    "gh_pr_create",
    "gh_pr_merge",
    "gh_issues_write",
    "gh_releases_write",
    "gh_repo_create",
    "gl_access",
    "gl_access_write",
    "gl_repos_read",
    "gl_pipeline_read",
    "gl_pipeline_write",
    "gl_mr_read",
    "gl_issues_read",
    "gl_releases_read",
    "gl_pull",
    "gl_commit",
    "gl_branch_delete",
    "gl_mr_write",
    "gl_mr_create",
    "gl_mr_merge",
    "gl_issues_write",
    "gl_releases_write",
    "gl_repo_create",
];

/// The GitHub API origin; a GitHub credential is valid only for it.
pub const GITHUB_ORIGIN: &str = "https://api.github.com";
/// The GitLab.com origin; a self-hosted grant pins its own `https` origin instead.
pub const GITLAB_ORIGIN: &str = "https://gitlab.com";

/// The most grants one user may hold per provider.
pub const MAX_GRANTS: usize = 32;
/// The longest branch pattern a grant may list.
pub const MAX_BRANCH_PATTERN: usize = 120;
/// The longest grant reason shown in the access panel.
pub const MAX_REASON: usize = 300;
/// The most files one pull writes into the sandbox.
pub const MAX_PULL_FILES: usize = 500;
/// The largest file one pull writes (one sandbox write).
pub const MAX_PULL_FILE_BYTES: u64 = 512 * 1024;
/// The most bytes one pull writes in total.
pub const MAX_PULL_TOTAL_BYTES: u64 = 8 * 1024 * 1024;
/// The most files one commit changes.
pub const MAX_COMMIT_FILES: usize = 500;
/// The largest file one commit accepts.
pub const MAX_COMMIT_FILE_BYTES: u64 = 10 * 1024 * 1024;
/// The most bytes one commit changes in total.
pub const MAX_COMMIT_TOTAL_BYTES: u64 = 50 * 1024 * 1024;

/// Whether `path` is a plain repository-relative file path.
#[must_use]
pub fn valid_repo_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1024
        && !path.starts_with('/')
        && !path.ends_with('/')
        && !path.contains('\\')
        && !path
            .split('/')
            .any(|part| part.is_empty() || part == "." || part == "..")
        && !path.chars().any(char::is_control)
}

/// Whether `path` is a branch name Git accepts.
#[must_use]
pub fn valid_branch_name(branch: &str) -> bool {
    !branch.is_empty()
        && branch.len() <= 250
        && !branch.starts_with('/')
        && !branch.ends_with('/')
        && !branch.contains("..")
        && !branch.contains("//")
        && !branch.chars().any(|c| {
            c.is_control()
                || c.is_whitespace()
                || matches!(c, '~' | '^' | ':' | '?' | '*' | '[' | '\\')
        })
}

/// A provider's fixed origin for the default credential.
#[must_use]
pub fn provider_origin(provider: &str) -> Option<&'static str> {
    match provider {
        "github" => Some(GITHUB_ORIGIN),
        "gitlab" => Some(GITLAB_ORIGIN),
        _ => None,
    }
}

/// Whether `provider` is one of the two abilities this module serves.
#[must_use]
pub fn valid_provider(provider: &str) -> bool {
    provider_origin(provider).is_some()
}

/// What a grant lets a call do.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Read,
    ReadWrite,
}

/// An optional permission the user ticks in the panel; every one is off by default.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Allow {
    #[serde(default)]
    pub merge: bool,
    #[serde(default)]
    pub force_push: bool,
    #[serde(default)]
    pub delete_branch: bool,
    #[serde(default)]
    pub create_repo: bool,
}

/// One repository inside a grant: the display name, and the provider's numeric ID when it
/// was resolved, so a renamed or transferred repository does not change reach silently.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RepoRef {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
}

/// How far a grant reaches.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Scope {
    /// Every repository the token can reach, now and later.
    Account,
    /// A listed set of repositories.
    Repos { repos: Vec<RepoRef> },
    /// One repository; reads anywhere, writes only to matching branches.
    Branch {
        repo: RepoRef,
        branches: Vec<String>,
    },
}

/// One saved reach control for the caller's token.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    pub grant_id: String,
    pub provider: String,
    pub credential: String,
    pub origin: String,
    pub account: String,
    pub scope: Scope,
    pub access: Access,
    #[serde(default)]
    pub allow: Allow,
    /// `["*"]`, or the agent ids that may use it.
    #[serde(default = "all_agents")]
    pub agents: Vec<String>,
    pub created_by: String,
    pub created_at: u64,
    #[serde(default)]
    pub expires_at: Option<u64>,
    #[serde(default)]
    pub note: String,
}

fn all_agents() -> Vec<String> {
    vec!["*".to_owned()]
}

/// What a call wants to do with a repository.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Read,
    Write,
    Merge,
    ForcePush,
    DeleteBranch,
    CreateRepo,
}

impl Operation {
    /// Whether the operation changes provider state (and so needs `read_write`).
    fn changes(self) -> bool {
        !matches!(self, Self::Read | Self::CreateRepo)
    }
}

/// One call's grant question.
pub struct Check<'a> {
    pub provider: &'a str,
    pub credential: Option<&'a str>,
    /// The repository the call reaches, when it names one.
    pub repo: Option<&'a str>,
    /// The provider's numeric ID for `repo`, when the call already resolved it.
    pub repo_id: Option<u64>,
    /// The branch or ref actually written, when the call writes one.
    pub branch: Option<&'a str>,
    pub operation: Operation,
    pub agent: &'a str,
    pub now: u64,
}

/// Why a call is not authorized. The adapter turns each into a result with the next step.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Deny {
    /// No grant matches the provider, credential, repository and agent.
    NoGrant,
    /// The grant is read-only.
    ReadOnly,
    /// The written branch is outside the grant.
    BranchOutside,
    /// The repository was transferred or recreated under its old name.
    RepositoryMoved,
    /// The operation needs a permission flag the user did not tick.
    MergeFlag,
    ForcePushFlag,
    DeleteBranchFlag,
    CreateRepoFlag,
    /// Creating repositories needs the whole-account scope.
    AccountScope,
}

impl Deny {
    /// The next step the result tells the agent to take.
    #[must_use]
    pub fn next(self, provider: &str) -> &'static str {
        match self {
            Self::NoGrant | Self::RepositoryMoved => request_tool(provider),
            Self::ReadOnly | Self::BranchOutside | Self::MergeFlag | Self::ForcePushFlag => {
                request_tool(provider)
            }
            Self::DeleteBranchFlag => request_tool(provider),
            Self::CreateRepoFlag | Self::AccountScope => request_tool(provider),
        }
    }

    /// One sentence explaining the refusal.
    #[must_use]
    pub fn message(self) -> &'static str {
        match self {
            Self::NoGrant => "No access grant covers this repository.",
            Self::ReadOnly => "The grant for this repository is read-only.",
            Self::BranchOutside => "The grant does not cover this branch.",
            Self::RepositoryMoved => {
                "The repository's provider ID changed, so its grant is suspended."
            }
            Self::MergeFlag => "The user did not allow merging in this grant.",
            Self::ForcePushFlag => "The user did not allow force pushes in this grant.",
            Self::DeleteBranchFlag => "The user did not allow deleting branches in this grant.",
            Self::CreateRepoFlag => "The user did not allow creating repositories.",
            Self::AccountScope => {
                "Creating a repository needs a grant that covers the whole account."
            }
        }
    }
}

/// The access tool a refusal points at, named for the provider.
#[must_use]
pub fn request_tool(provider: &str) -> &'static str {
    match provider {
        "gitlab" => "gl_access_write",
        _ => "gh_access_write",
    }
}

/// Whether a grant is live at `now`.
#[must_use]
pub fn is_active(grant: &Grant, now: u64) -> bool {
    grant.expires_at.is_none_or(|expires| expires > now)
}

/// Whether the grant may be used by `agent`.
#[must_use]
pub fn allows_agent(grant: &Grant, agent: &str) -> bool {
    grant.agents.iter().any(|name| name == "*" || name == agent)
}

/// What a GitHub code search without a repository may cover for `agent` with the token named
/// `credential`: the repositories of its live grants of that token, and whether one of them
/// covers the whole account. Grants for other agents or other tokens never widen it.
#[must_use]
pub fn search_scope(
    grants: &[Grant],
    credential: &str,
    agent: &str,
    now: u64,
) -> (Vec<String>, bool) {
    let usable = grants.iter().filter(|grant| {
        grant.provider == "github"
            && grant.credential == credential
            && is_active(grant, now)
            && allows_agent(grant, agent)
    });
    let mut repos = Vec::new();
    let mut account_wide = false;
    for grant in usable {
        match &grant.scope {
            Scope::Account => account_wide = true,
            Scope::Repos { repos: listed } => {
                repos.extend(listed.iter().map(|repo| repo.name.clone()));
            }
            Scope::Branch { repo, .. } => repos.push(repo.name.clone()),
        }
    }
    (repos, account_wide)
}

/// Resolve `check` against `grants`. The most specific matching grant decides; a more
/// specific denial never falls back to a broader grant.
pub fn authorize<'a>(
    grants: &'a [Grant],
    check: &Check<'_>,
) -> std::result::Result<&'a Grant, Deny> {
    let mut best: Option<(u8, &Grant)> = None;
    let mut moved = false;
    for grant in grants {
        if grant.provider != check.provider
            || !is_active(grant, check.now)
            || !allows_agent(grant, check.agent)
            || check
                .credential
                .is_some_and(|name| !name.is_empty() && grant.credential != name)
        {
            continue;
        }
        let Some(rank) = matches_scope(&grant.scope, check, &mut moved) else {
            continue;
        };
        if best.is_none_or(|(current, _)| rank > current) {
            best = Some((rank, grant));
        }
    }
    let Some((_, grant)) = best else {
        return Err(if moved {
            Deny::RepositoryMoved
        } else {
            Deny::NoGrant
        });
    };
    evaluate(grant, check)
}

/// How specific a grant is when it matches, or `None` when it does not.
fn matches_scope(scope: &Scope, check: &Check<'_>, moved: &mut bool) -> Option<u8> {
    match scope {
        Scope::Account => Some(0),
        Scope::Repos { repos } => {
            let repo = check.repo?;
            repos
                .iter()
                .find(|entry| repo_matches(entry, repo, check.repo_id))
                .map(|_| 1)
        }
        Scope::Branch { repo, .. } => {
            let name = check.repo?;
            if repo.name.eq_ignore_ascii_case(name) {
                if let (Some(recorded), Some(current)) = (repo.id, check.repo_id) {
                    if recorded != current {
                        *moved = true;
                        return None;
                    }
                }
                Some(2)
            } else if repo.id.is_some() && check.repo_id == repo.id {
                Some(2)
            } else {
                None
            }
        }
    }
}

fn repo_matches(entry: &RepoRef, name: &str, id: Option<u64>) -> bool {
    entry.name.eq_ignore_ascii_case(name) || (entry.id.is_some() && entry.id == id)
}

fn evaluate<'a>(grant: &'a Grant, check: &Check<'_>) -> std::result::Result<&'a Grant, Deny> {
    if check.operation.changes() && grant.access == Access::Read {
        return Err(Deny::ReadOnly);
    }
    match grant.scope {
        Scope::Account | Scope::Repos { .. } => {}
        Scope::Branch { .. } => {
            // A branch grant limits ref writes; repository-level writes such as comments,
            // issue updates and releases need only read_write on the repository.
            if check.operation.changes() {
                if let Some(branch) = check.branch {
                    let Scope::Branch { branches, .. } = &grant.scope else {
                        unreachable!("match arm")
                    };
                    if !branches
                        .iter()
                        .any(|pattern| branch_matches(pattern, branch))
                    {
                        return Err(Deny::BranchOutside);
                    }
                }
            }
        }
    }
    match check.operation {
        Operation::Merge if !grant.allow.merge => Err(Deny::MergeFlag),
        Operation::ForcePush if !grant.allow.force_push => Err(Deny::ForcePushFlag),
        Operation::DeleteBranch if !grant.allow.delete_branch => Err(Deny::DeleteBranchFlag),
        Operation::CreateRepo => {
            if !matches!(grant.scope, Scope::Account) {
                Err(Deny::AccountScope)
            } else if !grant.allow.create_repo {
                Err(Deny::CreateRepoFlag)
            } else {
                Ok(grant)
            }
        }
        _ => Ok(grant),
    }
}

/// Whether `pattern` covers `branch`: `*` matches any run of characters, everything else is
/// literal.
#[must_use]
pub fn branch_matches(pattern: &str, branch: &str) -> bool {
    let (mut p, mut b) = (0usize, 0usize);
    let pat = pattern.as_bytes();
    let text = branch.as_bytes();
    let mut star: Option<(usize, usize)> = None;
    while b < text.len() {
        if p < pat.len() && pat[p] == b'*' {
            star = Some((p, b));
            p += 1;
        } else if p < pat.len() && pat[p] == text[b] {
            p += 1;
            b += 1;
        } else if let Some((sp, sb)) = star {
            p = sp + 1;
            b = sb + 1;
            star = Some((sp, sb + 1));
        } else {
            return false;
        }
    }
    while p < pat.len() && pat[p] == b'*' {
        p += 1;
    }
    p == pat.len()
}

/// Whether a branch pattern is acceptable in a grant.
#[must_use]
pub fn valid_branch_pattern(pattern: &str) -> bool {
    !pattern.is_empty()
        && pattern.len() <= MAX_BRANCH_PATTERN
        && pattern.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'*' | b'/' | b'-' | b'_' | b'.' | b'@' | b'{' | b'}' | b'+'
                )
        })
        && !pattern.split('/').any(|part| part == "..")
}

/// Whether `name` is an `owner/name` repository without a path or traversal.
#[must_use]
pub fn valid_repo_name(name: &str) -> bool {
    let mut parts = name.split('/');
    let (Some(owner), Some(repo), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let ok = |part: &str| {
        !part.is_empty()
            && part.len() <= 100
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    ok(owner) && ok(repo)
}

/// The provider's numeric repository ID, when a grant recorded it.
#[must_use]
pub fn repo_id(grant: &Grant, repo: &str) -> Option<u64> {
    let entries: Vec<&RepoRef> = match &grant.scope {
        Scope::Repos { repos } => repos.iter().collect(),
        Scope::Branch { repo, .. } => vec![repo],
        Scope::Account => Vec::new(),
    };
    entries
        .into_iter()
        .find(|entry| entry.name.eq_ignore_ascii_case(repo))
        .and_then(|entry| entry.id)
}

/// A validated request the panel may show: the agent's proposal, never the final word.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Proposal {
    pub scope: Scope,
    pub access: Access,
    pub reason: String,
}

/// Validate the agent's `request` arguments into a proposal. `Err` is a sentence the
/// argument hint repeats.
pub fn proposal(
    scope_kind: &str,
    repos: &[String],
    repo: Option<&str>,
    branches: &[String],
    access: &str,
    reason: &str,
) -> std::result::Result<Proposal, &'static str> {
    let reason = reason.trim();
    if reason.is_empty() || reason.chars().count() > MAX_REASON {
        return Err("reason is 1 to 300 characters and tells the user what the access is for");
    }
    let access = match access {
        "read" => Access::Read,
        "read_write" => Access::ReadWrite,
        _ => return Err("access is read or read_write"),
    };
    let unscoped = |names: &[String]| -> std::result::Result<Vec<RepoRef>, &'static str> {
        names
            .iter()
            .map(|name| {
                let name = name.trim();
                if !valid_repo_name(name) {
                    return Err(
                        "repos are owner/name repository names, for example octo-user/site",
                    );
                }
                Ok(RepoRef {
                    name: name.to_owned(),
                    id: None,
                })
            })
            .collect()
    };
    let scope = match scope_kind {
        "account" => Scope::Account,
        "repos" => {
            if repos.is_empty() || repos.len() > 32 {
                return Err("repos lists 1 to 32 owner/name repositories for a repos grant");
            }
            Scope::Repos {
                repos: unscoped(repos)?,
            }
        }
        "branch" => {
            let repo = repo
                .map(str::trim)
                .filter(|name| valid_repo_name(name))
                .ok_or("repo is the one owner/name repository a branch grant covers")?;
            if branches.is_empty() || branches.len() > 32 {
                return Err("branches lists 1 to 32 branch names or patterns for a branch grant");
            }
            if let Some(bad) = branches.iter().find(|b| !valid_branch_pattern(b.trim())) {
                return Err(if bad.trim().len() > MAX_BRANCH_PATTERN {
                    "branch patterns are at most 120 characters"
                } else {
                    "branch patterns use letters, digits and * / - _ . @ { } + only"
                });
            }
            Scope::Branch {
                repo: RepoRef {
                    name: repo.to_owned(),
                    id: None,
                },
                branches: branches.iter().map(|b| b.trim().to_owned()).collect(),
            }
        }
        _ => return Err("scope_kind is account, repos or branch"),
    };
    Ok(Proposal {
        scope,
        access,
        reason: reason.to_owned(),
    })
}

/// The scope said in words for a result or the access list.
#[must_use]
pub fn scope_words(scope: &Scope) -> String {
    match scope {
        Scope::Account => "All repositories this token can reach".to_owned(),
        Scope::Repos { repos } if repos.len() == 1 => repos[0].name.clone(),
        Scope::Repos { repos } => format!(
            "{} repositories: {}",
            repos.len(),
            repos
                .iter()
                .map(|repo| repo.name.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Scope::Branch { repo, branches } => {
            format!("{} → branches {}", repo.name, branches.join(", "))
        }
    }
}

/// `text` with the token and its auth header values replaced, for provider error bodies.
#[must_use]
pub fn redact(text: &str, token: &str) -> String {
    if token.is_empty() {
        return text.to_owned();
    }
    let mut value = text.replace(token, "[redacted]");
    for prefix in ["Bearer ", "PRIVATE-TOKEN: "] {
        if let Some(rest) = value.strip_prefix(prefix) {
            value = format!("{prefix}[redacted]{}", &rest[token.len().min(rest.len())..]);
        }
    }
    value
}

/// The grants document's state from a `module_state` value.
#[must_use]
pub fn grants_from_state(state: &Value) -> Vec<Grant> {
    state["grants"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| serde_json::from_value(row.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

/// `state` with `grants` replaced.
pub fn state_with_grants(state: &Value, grants: &[Grant]) -> Value {
    let mut state = state.clone();
    if !state.is_object() {
        state = Value::Object(serde_json::Map::new());
    }
    state["grants"] = serde_json::to_value(grants).unwrap_or(Value::Array(Vec::new()));
    state
}

/// Whether `id` looks like a grant ID this module issued.
#[must_use]
pub fn valid_grant_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// A fresh grant ID from caller-supplied entropy (the adapter seeds it with the run).
#[must_use]
pub fn grant_id(seed: &Value) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(serde_json::to_vec(seed).unwrap_or_default());
    hex::encode(&digest[..16])
}

/// Check that a credential name is a vault name.
#[must_use]
pub fn valid_credential(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Refuse a GitLab origin that would reach a private address or is not HTTPS.
///
/// # Errors
/// When the origin is not a plain `https` origin, has a path, or names a private host.
pub fn gitlab_origin(origin: &str) -> Result<String> {
    let rest = origin
        .strip_prefix("https://")
        .ok_or_else(|| anyhow::anyhow!("origin must start with https://"))?;
    let host = rest
        .split('/')
        .next()
        .filter(|host| !host.is_empty() && !host.contains('@') && !host.contains(':'))
        .ok_or_else(|| anyhow::anyhow!("origin is an https host, without a path or port"))?;
    let name = host.to_ascii_lowercase();
    let private = name == "localhost"
        || name.ends_with(".localhost")
        || name.ends_with(".local")
        || name.parse::<std::net::IpAddr>().is_ok_and(|ip| match ip {
            std::net::IpAddr::V4(ip) => {
                ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified()
            }
            std::net::IpAddr::V6(ip) => ip.is_loopback() || ip.is_unspecified(),
        });
    if private {
        bail!("origin must be a public host, not a private or loopback address");
    }
    Ok(format!("https://{host}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grant(scope: Scope, access: Access) -> Grant {
        Grant {
            grant_id: "a".repeat(32),
            provider: "github".to_owned(),
            credential: "github".to_owned(),
            origin: GITHUB_ORIGIN.to_owned(),
            account: "octo-user".to_owned(),
            scope,
            access,
            allow: Allow::default(),
            agents: all_agents(),
            created_by: "user:1".to_owned(),
            created_at: 1,
            expires_at: None,
            note: String::new(),
        }
    }

    fn call<'a>(repo: &'a str, branch: Option<&'a str>, operation: Operation) -> Check<'a> {
        Check {
            provider: "github",
            credential: Some("github"),
            repo: Some(repo),
            repo_id: None,
            branch,
            operation,
            agent: "agent-1",
            now: 10,
        }
    }

    fn branch_scope(branches: &[&str], access: Access) -> Grant {
        grant(
            Scope::Branch {
                repo: RepoRef {
                    name: "octo-user/site".to_owned(),
                    id: Some(7),
                },
                branches: branches.iter().map(|b| (*b).to_owned()).collect(),
            },
            access,
        )
    }

    #[test]
    fn branch_patterns_match_glob_stars_only() {
        assert!(branch_matches("main", "main"));
        assert!(!branch_matches("main", "main2"));
        assert!(branch_matches("agent/*", "agent/fix"));
        assert!(branch_matches("agent/*", "agent/fix/sub"));
        assert!(branch_matches("*", "anything"));
        assert!(branch_matches("release/*", "release/1.0"));
        assert!(!branch_matches("release/*", "releases/1.0"));
        assert!(valid_branch_pattern("agent/*") && !valid_branch_pattern("a b"));
    }

    #[test]
    fn a_branch_grant_reads_anywhere_and_writes_only_matching_branches() {
        let grants = [branch_scope(&["agent/*"], Access::ReadWrite)];
        assert!(authorize(&grants, &call("octo-user/site", None, Operation::Read)).is_ok());
        assert!(authorize(
            &grants,
            &call("octo-user/site", Some("main"), Operation::Read)
        )
        .is_ok());
        assert!(authorize(
            &grants,
            &call("octo-user/site", Some("agent/fix"), Operation::Write)
        )
        .is_ok());
        assert_eq!(
            authorize(
                &grants,
                &call("octo-user/site", Some("main"), Operation::Write)
            ),
            Err(Deny::BranchOutside)
        );
        assert_eq!(
            authorize(&grants, &call("octo-user/other", None, Operation::Read)),
            Err(Deny::NoGrant)
        );
    }

    #[test]
    fn a_branch_grant_still_allows_repository_level_writes() {
        let grants = [branch_scope(&["agent/*"], Access::ReadWrite)];
        assert!(
            authorize(&grants, &call("octo-user/site", None, Operation::Write)).is_ok(),
            "a comment or issue update names no branch"
        );
        assert_eq!(
            authorize(
                &grants,
                &call("octo-user/site", Some("main"), Operation::Write)
            ),
            Err(Deny::BranchOutside)
        );
    }

    #[test]
    fn a_read_grant_never_writes_and_flags_gate_dangerous_operations() {
        let grants = [branch_scope(&["main"], Access::Read)];
        assert_eq!(
            authorize(
                &grants,
                &call("octo-user/site", Some("main"), Operation::Write)
            ),
            Err(Deny::ReadOnly)
        );
        let mut writable = branch_scope(&["main"], Access::ReadWrite);
        assert_eq!(
            authorize(
                std::slice::from_ref(&writable),
                &call("octo-user/site", Some("main"), Operation::Merge)
            ),
            Err(Deny::MergeFlag)
        );
        writable.allow.merge = true;
        assert!(authorize(
            &[writable],
            &call("octo-user/site", Some("main"), Operation::Merge)
        )
        .is_ok());
    }

    #[test]
    fn account_scope_covers_new_repositories_and_gates_create() {
        let mut account = grant(Scope::Account, Access::ReadWrite);
        assert!(authorize(
            std::slice::from_ref(&account),
            &call("any/new", Some("main"), Operation::Write)
        )
        .is_ok());
        assert_eq!(
            authorize(
                std::slice::from_ref(&account),
                &call("any/new", None, Operation::CreateRepo)
            ),
            Err(Deny::CreateRepoFlag)
        );
        account.allow.create_repo = true;
        assert!(authorize(&[account], &call("any/new", None, Operation::CreateRepo)).is_ok());
    }

    #[test]
    fn expiry_agent_and_credential_limits_apply() {
        let mut scoped = grant(Scope::Account, Access::Read);
        scoped.expires_at = Some(5);
        assert_eq!(
            authorize(&[scoped], &call("octo/site", None, Operation::Read)),
            Err(Deny::NoGrant)
        );
        let mut limited = grant(Scope::Account, Access::Read);
        limited.agents = vec!["other-agent".to_owned()];
        assert_eq!(
            authorize(&[limited], &call("octo/site", None, Operation::Read)),
            Err(Deny::NoGrant)
        );
    }

    #[test]
    fn the_most_specific_grant_decides_without_falling_back() {
        let broad = grant(Scope::Account, Access::ReadWrite);
        let narrow = branch_scope(&["agent/*"], Access::Read);
        let grants = [broad, narrow];
        assert_eq!(
            authorize(
                &grants,
                &call("octo-user/site", Some("main"), Operation::Write)
            ),
            Err(Deny::ReadOnly)
        );
        assert!(authorize(
            &grants,
            &call("octo-user/site", Some("agent/x"), Operation::Write)
        )
        .is_err());
        assert!(authorize(
            &grants,
            &call("elsewhere/repo", Some("main"), Operation::Write)
        )
        .is_ok());
    }

    #[test]
    fn a_repository_id_change_suspends_the_grant() {
        let grants = [branch_scope(&["main"], Access::ReadWrite)];
        let mut check = call("octo-user/site", Some("main"), Operation::Write);
        check.repo_id = Some(8);
        assert_eq!(authorize(&grants, &check), Err(Deny::RepositoryMoved));
        check.repo_id = Some(7);
        assert!(authorize(&grants, &check).is_ok());
    }

    #[test]
    fn proposals_are_validated_before_the_panel_sees_them() {
        assert!(proposal("account", &[], None, &[], "read", "read my repos").is_ok());
        assert!(proposal(
            "repos",
            &["octo/site".into()],
            None,
            &[],
            "read_write",
            "edit"
        )
        .is_ok());
        assert!(proposal(
            "branch",
            &[],
            Some("octo/site"),
            &["agent/*".into()],
            "read_write",
            "edit"
        )
        .is_ok());
        assert!(proposal("branch", &[], None, &["main".into()], "read", "edit").is_err());
        assert!(proposal("repos", &["../etc".into()], None, &[], "read", "edit").is_err());
        assert!(proposal("repos", &["octo/site".into()], None, &[], "write", "edit").is_err());
        assert!(proposal("account", &[], None, &[], "read", "").is_err());
    }

    #[test]
    fn redaction_removes_the_token_from_provider_text() {
        let text = "bad token: ghx_123 and Bearer ghx_123";
        let out = redact(text, "ghx_123");
        assert!(!out.contains("ghx_123"));
        assert!(out.contains("[redacted]"));
    }

    #[test]
    fn state_round_trip_keeps_grants() {
        let grants = vec![branch_scope(&["main"], Access::ReadWrite)];
        let state = state_with_grants(&Value::Null, &grants);
        assert_eq!(grants_from_state(&state), grants);
        assert_eq!(grants_from_state(&Value::Null), Vec::new());
        assert!(valid_grant_id(&"b".repeat(32)) && !valid_grant_id("short"));
    }

    #[test]
    fn self_hosted_origins_must_be_public_https() {
        assert_eq!(
            gitlab_origin("https://git.example.com").expect("https origin"),
            "https://git.example.com"
        );
        for bad in [
            "http://git.example.com",
            "https://127.0.0.1",
            "https://localhost",
            "https://10.1.2.3/x",
            "https://user@git.example.com",
        ] {
            assert!(gitlab_origin(bad).is_err(), "{bad}");
        }
    }

    /// A search without a repository covers only this agent's live grants of this token.
    #[test]
    fn code_search_covers_only_this_agents_grants_of_this_token() {
        let repos = |names: &[&str]| Scope::Repos {
            repos: names
                .iter()
                .map(|name| RepoRef {
                    name: (*name).to_owned(),
                    id: None,
                })
                .collect(),
        };
        let mut site = grant(repos(&["alice/site"]), Access::Read);
        site.agents = vec!["bobs".to_owned()];
        let mut secret = grant(repos(&["alice/secret"]), Access::Read);
        secret.agents = vec!["own".to_owned()];
        let mut other_token = grant(repos(&["alice/other"]), Access::Read);
        other_token.credential = "github_work".to_owned();
        let mut expired = grant(repos(&["alice/old"]), Access::Read);
        expired.expires_at = Some(5);
        let mut gitlab = grant(repos(&["alice/lab"]), Access::Read);
        gitlab.provider = "gitlab".to_owned();
        let grants = [site, secret, other_token, expired, gitlab];
        assert_eq!(
            search_scope(&grants, "github", "bobs", 10),
            (vec!["alice/site".to_owned()], false)
        );
        assert_eq!(
            search_scope(&grants, "github", "own", 10),
            (vec!["alice/secret".to_owned()], false)
        );
        assert_eq!(
            search_scope(&grants, "github", "carols", 10),
            (vec![], false)
        );
        let mut account = grant(Scope::Account, Access::Read);
        account.agents = vec!["own".to_owned()];
        assert_eq!(
            search_scope(&[account.clone()], "github", "own", 10),
            (vec![], true)
        );
        assert_eq!(
            search_scope(&[account], "github", "bobs", 10),
            (vec![], false)
        );
    }
}
