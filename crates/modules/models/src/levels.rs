//! Models per member level (docs/model-assignment.md, "Models per member level"): which of an
//! agent's models a level may use for its chats, which one it starts on (also per execution mode)
//! and its highest effort. The agent's own `model_levels` document holds a sparse record per level;
//! operators have the roster itself. A level never has more than the levels above it.
use crate::model_selection::{Catalog, ModelRole, RoleAssignment};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Agent overlay document name, beside the backup policy's.
pub const DOCUMENT: &str = "model_levels";
/// Every effort, lowest first.
pub const EFFORTS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LevelModels {
    /// The roster entries the level may use; absent: every one the level above has.
    pub entry_ids: Option<Vec<String>>,
    /// The entry its chats start on; absent: as the level above.
    pub standard: Option<String>,
    /// The same per execution mode id.
    pub mode_models: BTreeMap<String, String>,
    pub max_effort: Option<String>,
}

fn rank(effort: &str) -> Option<usize> {
    EFFORTS.iter().position(|known| *known == effort)
}

/// Checks a `model_levels` overlay. An entry that left the roster is not an error: it is ignored.
pub fn validate(overlay: &Value) -> Result<(), String> {
    let map = overlay
        .as_object()
        .ok_or("Model levels must be an object")?;
    if let Some(key) = map.keys().find(|key| *key != "levels") {
        return Err(format!("Unknown model levels key {key}"));
    }
    let levels = match map.get("levels") {
        None | Some(Value::Null) => return Ok(()),
        Some(Value::Object(levels)) => levels,
        Some(_) => return Err("levels must be an object".into()),
    };
    for (id, value) in levels {
        if id == "operator" {
            return Err("Operators have the agent's own models".into());
        }
        let level: LevelModels =
            serde_json::from_value(value.clone()).map_err(|error| format!("{id}: {error}"))?;
        if level.entry_ids.as_ref().is_some_and(Vec::is_empty) {
            return Err(format!("{id} needs at least one model"));
        }
        if level
            .max_effort
            .as_deref()
            .is_some_and(|e| rank(e).is_none())
        {
            return Err(format!("{id}: unknown effort"));
        }
    }
    Ok(())
}

/// One level's models with everything the levels above it take away.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Allowed {
    entries: Option<BTreeSet<String>>,
    standard: Option<String>,
    mode_models: BTreeMap<String, String>,
    max_effort: Option<usize>,
}

/// `ladder` is the level itself, then each level above it. A record that does not parse leaves
/// only operators unlimited, so it is read as an empty allowance.
pub fn allowed<'a>(overlay: &Value, ladder: impl IntoIterator<Item = &'a str>) -> Allowed {
    let mut found = Allowed::default();
    for id in ladder {
        let value = &overlay["levels"][id];
        if value.is_null() || id == "operator" {
            continue;
        }
        let Ok(level) = serde_json::from_value::<LevelModels>(value.clone()) else {
            found.entries = Some(BTreeSet::new());
            continue;
        };
        if let Some(ids) = level.entry_ids {
            let ids: BTreeSet<String> = ids.into_iter().collect();
            found.entries = Some(match found.entries.take() {
                Some(own) => own.intersection(&ids).cloned().collect(),
                None => ids,
            });
        }
        // The nearest level's choice counts.
        found.standard = found.standard.take().or(level.standard);
        for (mode, entry) in level.mode_models {
            found.mode_models.entry(mode).or_insert(entry);
        }
        if let Some(cap) = level.max_effort.as_deref().and_then(rank) {
            found.max_effort = Some(found.max_effort.map_or(cap, |own| own.min(cap)));
        }
    }
    found
}

impl Allowed {
    pub fn unlimited(&self) -> bool {
        *self == Self::default()
    }

    pub fn has(&self, entry: &str) -> bool {
        self.entries
            .as_ref()
            .is_none_or(|entries| entries.contains(entry))
    }

    /// The highest of `levels` within the ceiling and no higher than `wanted`; the model's lowest
    /// when all are above it.
    pub fn effort(&self, levels: &[String], wanted: Option<&str>) -> Option<String> {
        let Some(cap) = self.max_effort else {
            return wanted.map(str::to_owned);
        };
        let cap = wanted.and_then(rank).map_or(cap, |wanted| wanted.min(cap));
        let mut known: Vec<(usize, &String)> = levels
            .iter()
            .filter_map(|level| Some((rank(level)?, level)))
            .collect();
        known.sort();
        known
            .iter()
            .rev()
            .find(|(at, _)| *at <= cap)
            .or(known.first())
            .map(|(_, level)| (*level).clone())
    }

    pub fn allows_effort(&self, effort: &str) -> bool {
        match (self.max_effort, rank(effort)) {
            (Some(cap), Some(at)) => at <= cap,
            _ => true,
        }
    }

    /// The catalogue as this level's chats may use it: the roster without the other models, on the
    /// level's own defaults, each model's effort within the ceiling. `efforts` names a model's
    /// levels and its provider default. Jobs of the agent itself keep the whole catalogue.
    pub fn narrow(
        &self,
        catalog: &Catalog,
        agent: &str,
        efforts: impl Fn(&str) -> (Vec<String>, Option<String>),
    ) -> Catalog {
        let mut narrowed = catalog.clone();
        let Some(roster) = narrowed.agent_models.get_mut(agent) else {
            return narrowed;
        };
        roster.entry_ids.retain(|id| self.has(id));
        let text = |id: &String| {
            roster.entry_ids.contains(id)
                && catalog
                    .entries
                    .get(id)
                    .is_some_and(|entry| ModelRole::Standard.supported_by(entry))
        };
        let own = self.standard.clone().filter(&text);
        let kept = roster
            .roles
            .get(&ModelRole::Standard)
            .map(|role| role.entry_id.clone())
            .filter(&text);
        // Neither is left: the first model that is.
        let standard = own
            .clone()
            .or(kept)
            .or_else(|| roster.entry_ids.iter().find(|id| text(id)).cloned());
        let mut modes = BTreeMap::new();
        for (mode, entry) in self.mode_models.iter().chain(
            // The level's own default outranks the agent's mode models, not its own.
            roster.mode_models.iter().filter(|_| own.is_none()),
        ) {
            if text(entry) {
                modes.entry(mode.clone()).or_insert_with(|| entry.clone());
            }
        }
        roster.mode_models = modes;
        match standard {
            Some(entry_id) => {
                let mut role = roster
                    .roles
                    .get(&ModelRole::Standard)
                    .cloned()
                    .unwrap_or_else(|| RoleAssignment::new(entry_id.clone()));
                role.entry_id = entry_id;
                roster.roles.insert(ModelRole::Standard, role);
            }
            None => {
                roster.roles.remove(&ModelRole::Standard);
            }
        }
        if self.max_effort.is_some() {
            for id in roster.entry_ids.clone() {
                let (levels, default) = efforts(&id);
                let wanted = roster.efforts.get(&id).cloned().or(default);
                if let Some(effort) = self.effort(&levels, wanted.as_deref()) {
                    roster.efforts.insert(id, effort);
                }
            }
        }
        narrowed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn overlay() -> Value {
        json!({"levels": {
            "member": {"entry_ids": ["big", "small"], "max_effort": "high"},
            "visitor": {"entry_ids": ["small", "other"], "standard": "small", "max_effort": "low"}}})
    }

    #[test]
    fn a_level_never_has_more_than_the_levels_above() {
        let visitor = allowed(&overlay(), ["visitor", "member", "operator"]);
        assert!(visitor.has("small") && !visitor.has("big") && !visitor.has("other"));
        assert!(!visitor.allows_effort("medium") && visitor.allows_effort("low"));
        let member = allowed(&overlay(), ["member", "operator"]);
        assert!(member.has("big") && !member.has("other") && member.allows_effort("high"));
        assert!(allowed(&overlay(), ["operator"]).unlimited());
        // A custom level with nothing of its own is as the level above it.
        assert_eq!(
            allowed(&overlay(), ["level_a", "member", "operator"]),
            member
        );
        let broken = json!({"levels": {"visitor": {"entry_ids": 3}}});
        assert!(!allowed(&broken, ["visitor"]).has("small"));
    }

    #[test]
    fn an_effort_goes_down_to_what_the_model_has() {
        let visitor = allowed(&overlay(), ["visitor", "member"]);
        let levels = ["low", "medium", "high"].map(String::from);
        assert_eq!(visitor.effort(&levels, Some("high")).unwrap(), "low");
        assert_eq!(visitor.effort(&levels, None).unwrap(), "low");
        assert_eq!(visitor.effort(&levels[1..], None).unwrap(), "medium");
        assert_eq!(visitor.effort(&[], Some("high")), None);
        assert_eq!(
            Allowed::default().effort(&levels, Some("high")).unwrap(),
            "high"
        );
    }

    #[test]
    fn a_record_names_levels_models_and_efforts() {
        validate(&json!({})).unwrap();
        validate(&overlay()).unwrap();
        for bad in [
            json!({"levels": {"operator": {}}}),
            json!({"levels": {"visitor": {"entry_ids": []}}}),
            json!({"levels": {"visitor": {"max_effort": "huge"}}}),
            json!({"levels": {"visitor": {"price": 1}}}),
            json!({"other": 1}),
        ] {
            assert!(validate(&bad).is_err(), "{bad}");
        }
    }
}
