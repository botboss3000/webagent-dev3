//! Access owns live policy publication, locking, revisions and validation.
use crate::configuration::{validate_configuration, validate_pages};
use crate::storage::{RecordCodec, Repository};
use crate::Tier;
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use uuid::Uuid;
/// The live app policy (`live-files.json`), relative to the checkout: access, tiers and, in
/// its `storage` section, storage limits.
pub const LIVE_POLICY: &str = "config/access/policy.json";
const POLICY_LIMIT: u64 = 4 * 1024 * 1024;
/// The loop's live runtime file, read here only for its server-wide run limit.
const LOOP_RUNTIME: &str = "config/engine/loop-runtime.json";

/// The server-wide run limit, the loop's `scheduler.max_active_runs` (0: none). 0 too where
/// this process does not see the live files (fixtures) or the file cannot be read; the loop
/// itself refuses an unreadable runtime file.
pub fn server_run_ceiling() -> usize {
    if !webagent_configuration::live::writable() {
        return 0;
    }
    webagent_configuration::live::parsed(LOOP_RUNTIME, POLICY_LIMIT, |bytes| {
        let runtime: Value = serde_json::from_slice(bytes)?;
        let ceiling = runtime["scheduler"]["max_active_runs"].as_u64();
        Ok(usize::try_from(ceiling.unwrap_or(0))?)
    })
    .unwrap_or(0)
}

/// A valid policy as written in its file, with its digest.
fn parse_policy(bytes: &[u8]) -> Result<(Value, String)> {
    let value: Value = serde_json::from_slice(bytes)?;
    validate_configuration(&value)?;
    let digest = webagent_configuration::digest(&value);
    Ok((value, digest))
}

/// The policy in use, with its digest: the file's, with every level value above the server's
/// run limit lowered to that limit. A server limit below a level's (a hand edit or a release;
/// the settings pages refuse it) must not fail every access check and with it the start (#661).
/// The file is parsed once per version; the limit is compared on each use, so a change of
/// either file counts at once.
fn policy_in_use(path: &std::path::Path) -> Result<(Value, String)> {
    let (mut value, mut digest) =
        webagent_configuration::live::parsed_path(path, POLICY_LIMIT, parse_policy)?;
    if !crate::run_limits::lower_to_ceiling(&mut value, server_run_ceiling()).is_empty() {
        digest = webagent_configuration::digest(&value);
    }
    Ok((value, digest))
}

/// The server's run limit and the level values in the policy file that are above it, which
/// [`policy_in_use`] lowers: the administrators' report at start.
pub fn lowered_values(root: &std::path::Path) -> Result<(usize, Vec<crate::run_limits::Above>)> {
    let (value, _) =
        webagent_configuration::live::parsed_path(&policy_path(root), POLICY_LIMIT, parse_policy)?;
    let ceiling = server_run_ceiling();
    Ok((ceiling, crate::run_limits::above_ceiling(&value, ceiling)))
}

/// Refuse to save `limit` as the server's run limit while a level in the policy file asks for
/// more. Checked against the file's own values, not the lowered ones; nothing to check where
/// this process does not see the live files (fixtures).
pub fn check_server_limit(limit: usize) -> Result<()> {
    if !webagent_configuration::live::writable() {
        return Ok(());
    }
    let (policy, _) =
        webagent_configuration::live::parsed(LIVE_POLICY, POLICY_LIMIT, parse_policy)?;
    crate::run_limits::check_ceiling(&policy, limit)
}
/// Fresh-install tiers; which abilities their owners' agents get is in the ability manifests.
fn fresh_install_tiers() -> [Tier; 2] {
    let operator = Tier {
        id: crate::ADMINISTRATOR_TIER.into(),
        revision: 1,
        model_policy: None,
        max_sessions: 10_000,
        max_active_runs: 200,
        daily_turns: None,
        owner_limits: Default::default(),
    };
    let basic = Tier {
        id: crate::FREE_TIER.into(),
        revision: 1,
        model_policy: None,
        max_sessions: 10,
        max_active_runs: 2,
        daily_turns: None,
        owner_limits: Default::default(),
    };
    [operator, basic]
}
/// The live policy file in processes that save live files; a state-root file in fixtures.
pub fn policy_path(root: &std::path::Path) -> std::path::PathBuf {
    if webagent_configuration::live::writable() {
        return std::path::PathBuf::from(LIVE_POLICY);
    }
    root.join("config/access-policy.json")
}
/// The digest `live_access` records as the policy revision, from the same parser cache, for a
/// revision comparison (stream B4) that needs no account or agent read.
pub fn policy_digest(root: &std::path::Path) -> Result<String> {
    policy_in_use(&policy_path(root)).map(|(_, digest)| digest)
}
impl<C: RecordCodec> Repository<'_, C> {
    /// The live policy file in processes that save live files; a state-root file in fixtures.
    pub fn access_policy_path(&self) -> std::path::PathBuf {
        policy_path(self.root)
    }
    fn policy_exists(&self) -> bool {
        let path = self.access_policy_path();
        path.is_relative() || path.exists()
    }
    /// Serializes policy saves across the API and loop processes. Runtime coordination lives
    /// in the shared `/runtime/control` mount, never in `state/`; fixtures use their state root.
    pub fn policy_lock_path(&self) -> std::path::PathBuf {
        if webagent_configuration::live::writable() {
            // Cross-process lock for policy saves; app-only (the tool worker cannot reach it).
            return webagent_configuration::paths::runtime().join("control/access-policy.lock");
        }
        self.root.join("access-policy.lock")
    }
    pub fn policy_lock(&self) -> Result<std::fs::File> {
        let path = self.policy_lock_path();
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory)?;
        }
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(path)?;
        lock.lock()?;
        Ok(lock)
    }
    pub fn read_access_policy(&self) -> Result<Value> {
        self.read_access_policy_digested().map(|(value, _)| value)
    }
    /// The live policy with its digest, computed once per version of the file (the live
    /// parser cache keeps both) instead of hashing the whole policy at every access check;
    /// only while a level's value is lowered is it hashed each time.
    pub fn read_access_policy_digested(&self) -> Result<(Value, String)> {
        policy_in_use(&self.access_policy_path())
    }
    pub fn save_page_policy(&self, pages: Value, expected: u64) -> Result<Value> {
        validate_pages(&pages)?;
        let _lock = self.policy_lock()?;
        let mut policy = self.read_access_policy()?;
        if policy["revision"].as_u64().unwrap_or(0) != expected {
            return Err(anyhow!("Policy revision changed"));
        }
        policy["pages"] = pages;
        policy["revision"] = json!(expected
            .checked_add(1)
            .ok_or_else(|| anyhow!("Policy revision overflow"))?);
        self.write_access_policy(&policy)?;
        Ok(json!({"pages":policy["pages"],"revision":policy["revision"]}))
    }
    /// Seed the fresh-install tiers when the policy has none. Installed checkouts ship them in
    /// the live file, so this only fills state-root policies (fixtures).
    pub async fn init_policy_tiers(&self) -> Result<()> {
        if self.read_access_policy()?.get("tiers").is_some() {
            return Ok(());
        }
        let mut tiers = serde_json::Map::new();
        for tier in fresh_install_tiers() {
            tier.validate()?;
            tiers.insert(tier.id.clone(), serde_json::to_value(&tier)?);
        }
        let _lock = self.policy_lock()?;
        let mut policy = self.read_access_policy()?;
        if policy.get("tiers").is_none() {
            policy["tiers"] = Value::Object(tiers);
            policy["revision"] = json!(policy["revision"].as_u64().unwrap_or(0) + 1);
            self.write_access_policy(&policy)?;
        }
        Ok(())
    }
    pub fn ensure_account_ladder(&self) -> Result<()> {
        let _lock = self.policy_lock()?;
        let mut policy = self.read_access_policy()?;
        if policy.get("tier_order").is_some() {
            crate::account_ladder::order(&policy)?;
            return Ok(());
        }
        if policy["tiers"].get("anonymous").is_none() {
            let mut anonymous = policy["tiers"][crate::FREE_TIER].clone();
            if anonymous.is_null() {
                return Err(anyhow!("Free account tier missing"));
            }
            anonymous["id"] = json!("anonymous");
            policy["tiers"]["anonymous"] = anonymous;
        }
        policy["tier_order"] = json!(crate::account_ladder::order(&policy)?);
        policy["tier_names"] =
            json!({"administrator":"Administrator","free":"Free","anonymous":"Anonymous"});
        policy["revision"] = json!(policy["revision"]
            .as_u64()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| anyhow!("Policy revision overflow"))?);
        self.write_access_policy(&policy)
    }
    /// Save the policy. The callers' `value` comes from `read_access_policy`, so while the
    /// server's run limit is below a level's in the file it holds the lowered value; the file
    /// keeps its own wherever `value` still has the lowered one.
    pub fn write_access_policy(&self, value: &Value) -> Result<()> {
        self.write_policy(value, None)
    }
    /// [`Self::write_access_policy`] for a save of the level `tier` itself, whose values are
    /// written as given.
    pub(crate) fn write_level_policy(&self, value: &Value, tier: &str) -> Result<()> {
        self.write_policy(value, Some(tier))
    }
    fn write_policy(&self, value: &Value, saved_tier: Option<&str>) -> Result<()> {
        use std::io::Write;
        // A tier asking for more runs at once than the server holds is refused here.
        let ceiling = server_run_ceiling();
        crate::run_limits::check_ceiling(value, ceiling)?;
        let path = self.access_policy_path();
        if let Some(relative) = path.to_str().filter(|_| path.is_relative()) {
            // Callers hold policy_lock(); the broker also fences on the bytes read here.
            let current = webagent_configuration::live::read(relative, POLICY_LIMIT, |_| Ok(()))?;
            let mut value = value.clone();
            // An unreadable file has no values to keep; this save replaces it.
            let file = serde_json::from_slice(&current).unwrap_or_default();
            let replaced =
                crate::run_limits::keep_above_ceiling(&mut value, &file, ceiling, saved_tier);
            let mut body = serde_json::to_vec_pretty(&value)?;
            body.push(b'\n');
            webagent_configuration::live::write(relative, &body, &current)?;
            for (old, new) in replaced {
                tracing::warn!(
                    level = old.tier,
                    limit = old.name,
                    old = old.value,
                    %new,
                    server_limit = ceiling,
                    "Access policy save replaced a level limit above the server's run limit"
                );
            }
            return Ok(());
        }
        let directory = path
            .parent()
            .ok_or_else(|| anyhow!("Invalid policy path"))?;
        std::fs::create_dir_all(directory)?;
        use webagent_platform::fs::OpenOptionsExt;
        let temporary = directory.join(format!(".access-policy-{}.tmp", Uuid::new_v4()));
        let result = (|| -> Result<()> {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temporary)?;
            file.write_all(&serde_json::to_vec_pretty(value)?)?;
            file.write_all(b"\n")?;
            file.sync_all()?;
            std::fs::rename(&temporary, &path)?;
            webagent_platform::sync_dir(directory)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
        result?;
        Ok(())
    }
    pub fn init_access_policy(&self, legacy: Option<&Value>) -> Result<()> {
        if self.policy_exists() {
            self.read_access_policy()?;
            return Ok(());
        }

        let registration = webagent_accounts::RegistrationMode::from_legacy(legacy).policy_name();
        let _lock = self.policy_lock()?;
        if self.policy_exists() {
            self.read_access_policy()?;
            return Ok(());
        }
        self.write_access_policy(
            &json!({"schema_version":1,"revision":1,"registration":registration}),
        )
    }
    pub fn set_registration_policy(&self, registration: &str) -> Result<()> {
        self.set_registration_policy_revision(registration, None)
    }
    pub fn set_registration_policy_revision(
        &self,
        registration: &str,
        expected: Option<u64>,
    ) -> Result<()> {
        let mode = webagent_accounts::RegistrationMode::from_policy(
            &json!({"registration":registration}),
        )?;
        let _lock = self.policy_lock()?;
        let mut value = self.read_access_policy()?;
        if expected.is_some_and(|revision| revision != value["revision"].as_u64().unwrap_or(0)) {
            return Err(anyhow!("Policy revision changed"));
        }
        value["revision"] = json!(value["revision"]
            .as_u64()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or_else(|| anyhow!("Policy revision overflow"))?);
        mode.write_policy(&mut value)?;
        self.write_access_policy(&value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_edit_keeps_the_last_limits_of_the_website_pass() {
        let root = tempfile::tempdir().unwrap();
        let file = "config/access/policy.json";
        let path = root.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let roots = [root.path().to_owned()];
        let passes_after = |section: Value| {
            let policy = json!({"registration":"open","revision":1,"client_pass":section});
            std::fs::write(&path, policy.to_string()).unwrap();
            let (policy, _) =
                webagent_configuration::live::parsed_from(&roots, file, POLICY_LIMIT, parse_policy)
                    .unwrap();
            let limits = appcore_client_pass::Limits::from_policy(&policy).unwrap();
            (
                limits.passes_per_person_per_minute,
                limits.clock_allowance_seconds,
            )
        };
        assert_eq!(
            passes_after(json!({"passes_per_person_per_minute":7})),
            (7, 60)
        );
        let refused = json!({"passes_per_person_per_minute":8,
            "clock_allowance_seconds":4_000_000_000_u64});
        assert_eq!(passes_after(refused), (7, 60));
        assert_eq!(
            passes_after(json!({"passes_per_person_per_minute":9})),
            (9, 60)
        );
    }
}
