//! The manifest a pull writes into the sandbox folder so a later commit knows the base
//! commit, the branch and which files were actually pulled (text within limits).

use serde::{Deserialize, Serialize};

/// The manifest's file name inside the pulled folder.
pub const MANIFEST_FILE: &str = ".webagent-repo.json";

/// One pulled text file: repository path, its blob SHA at the base commit, and its size.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestFile {
    pub path: String,
    pub sha: String,
    pub size: u64,
}

/// What a pulled sandbox folder is: the repository at a ref, at a known commit.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RepoManifest {
    pub provider: String,
    pub origin: String,
    pub repo: String,
    pub branch: String,
    pub base_commit: String,
    pub files: Vec<ManifestFile>,
    pub pulled_at: u64,
}

/// The default sandbox folder for a pulled repository at a branch:
/// `repos/<provider>/<owner>/<name>@<branch>`.
#[must_use]
pub fn default_folder(provider: &str, repo: &str, branch: &str) -> String {
    let (owner, name) = repo.split_once('/').unwrap_or(("repo", repo));
    format!("repos/{provider}/{owner}/{name}@{branch}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_folder_names_the_branch() {
        assert_eq!(
            default_folder("github", "octo-user/site", "agent/fix"),
            "repos/github/octo-user/site@agent/fix"
        );
        assert_eq!(
            default_folder("gitlab", "group/site", "main"),
            "repos/gitlab/group/site@main"
        );
    }

    #[test]
    fn a_manifest_round_trips() {
        let manifest = RepoManifest {
            provider: "github".to_owned(),
            origin: "https://api.github.com".to_owned(),
            repo: "octo-user/site".to_owned(),
            branch: "main".to_owned(),
            base_commit: "a".repeat(40),
            files: vec![ManifestFile {
                path: "README.md".to_owned(),
                sha: "b".repeat(40),
                size: 12,
            }],
            pulled_at: 1,
        };
        let text = serde_json::to_string(&manifest).expect("serialize");
        assert_eq!(
            serde_json::from_str::<RepoManifest>(&text).expect("parse"),
            manifest
        );
    }
}
