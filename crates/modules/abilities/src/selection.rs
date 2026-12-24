use anyhow::{bail, Result};
use serde::Deserialize;
use serde_json::{json, Value};
/// Encode a content-free tool identity for the run projection.
pub fn marker(name: &str) -> String {
    format!("tool:{name}")
}

#[derive(Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct LoadArgs {
    #[serde(default)]
    pub ability_id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub skill_id: String,
}

/// The agent's `load_skill` input: one plain skill id, resolved to the single visible skill it names.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkillArgs {
    #[serde(default)]
    pub skill: String,
}

impl SkillArgs {
    /// The id to look up and record. Models sometimes add the `webagent_` prefix some tool
    /// lists show; the tool's own name loads.
    pub fn plain_id(&self) -> &str {
        self.skill.strip_prefix("webagent_").unwrap_or(&self.skill)
    }
}

/// Reject paths and accept only bounded catalog identifiers.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Check a resolved selector's kind and ids before any lookup.
pub fn validate_load(args: &LoadArgs) -> Result<()> {
    if !valid_id(&args.ability_id) {
        bail!(
            "Invalid bundled skill selector: ability id `{}` is not a plain id",
            args.ability_id
        );
    }
    if !valid_id(&args.skill_id) {
        bail!(
            "Invalid bundled skill selector: skill id `{}` is not a plain id",
            args.skill_id
        );
    }
    if !matches!(
        args.kind.as_str(),
        "ability" | "tool" | "selectable" | "own"
    ) {
        bail!(
            "Invalid bundled skill selector: kind `{}` is not ability, tool, selectable or own",
            args.kind
        );
    }
    if args.kind == "own" && args.ability_id != "base" {
        bail!(
            "Invalid bundled skill selector: an own skill must have ability id `base`, not `{}`",
            args.ability_id
        );
    }
    Ok(())
}

/// Compare stable identity; observational body hashes and revisions never pin later reads.
pub fn same_asset(left: &Value, right: &Value) -> bool {
    left["ability_id"] == right["ability_id"]
        && left["kind"] == right["kind"]
        && left["skill_id"] == right["skill_id"]
}

/// Persist selectors only after the caller fences the current native execution.
pub fn apply_selection(run: &mut Value, result: &Value) {
    if run["pending"]["name"] != "load_skill" || result["status"] != "success" {
        return;
    }
    let asset = &result["output"];
    let Ok(evidence) = serde_json::from_value::<SelectionEvidence>(asset.clone()) else {
        return;
    };
    let args = run["pending"]["arguments"].clone();
    let args = match args.as_str() {
        Some(raw) => serde_json::from_str::<Value>(raw).unwrap_or(Value::Null),
        None => args,
    };
    let Ok(pending) = serde_json::from_value::<SkillArgs>(args) else {
        return;
    };
    // The receipt must resolve the same plain id the pending call named.
    let same_selector = evidence.skill_id == pending.plain_id();
    let selector = LoadArgs {
        ability_id: evidence.ability_id.clone(),
        kind: evidence.kind.clone(),
        skill_id: evidence.skill_id.clone(),
    };
    if validate_load(&selector).is_err()
        || evidence.activates
        || !same_selector
        || !valid_hash(&evidence.sha256)
        || evidence.status != "loaded"
        || evidence.bytes == 0
        || evidence.context_source != "live_skill_catalog"
        || !valid_hash(&evidence.catalog_version)
        || !(evidence.source_kind == "untrusted_bundled_guidance"
            && evidence.kind != "own"
            && evidence.revision.is_none()
            || evidence.source_kind == "untrusted_agent_skill"
                && evidence.kind == "own"
                && evidence.revision.is_some_and(|r| r > 0))
    {
        return;
    }
    let mut selections = run["loaded_skills"].as_array().cloned().unwrap_or_default();
    if let Some(index) = selections.iter().position(|item| same_asset(item, asset)) {
        // Older runs may carry observational receipt fields. Normalize the same
        // identity in place so neither its order nor its future body is pinned.
        selections[index] = json!({"ability_id":asset["ability_id"],"kind":asset["kind"],
            "skill_id":asset["skill_id"]});
        run["loaded_skills"] = json!(selections);
        return;
    }
    selections.retain(|item| {
        !(item["ability_id"] == asset["ability_id"]
            && item["kind"] == asset["kind"]
            && item["skill_id"] == asset["skill_id"])
    });
    // Receipt hashes/revisions attest this read; they never pin future guidance.
    selections.push(
        json!({"ability_id":asset["ability_id"],"kind":asset["kind"],
        "skill_id":asset["skill_id"]}),
    );
    run["loaded_skills"] = json!(selections);
}

pub fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Deserialize)]
struct SelectionEvidence {
    ability_id: String,
    kind: String,
    skill_id: String,
    sha256: String,
    bytes: usize,
    source_kind: String,
    activates: bool,
    #[serde(default)]
    revision: Option<i64>,
    status: String,
    catalog_version: String,
    context_source: String,
}
