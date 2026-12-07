//! Ability-page skill changes reach a chat as history, not as rewritten instructions.
//!
//! The instructions keep each prompt-mode skill's text as it was at the session's first call
//! or last major reorder, so the provider's cached prefix stays valid. At the start of the
//! next turn a skill newly loaded on the ability page joins the history as a `load_skill`
//! exchange with its text, and a changed one as an `updated` exchange whose text is a diff
//! against the text the model last read. A skill switched off keeps its frozen text in the
//! instructions and gets a `removed` exchange telling the model to stop following it. A major
//! reorder clears the state, and the next call freezes the current texts again.
use crate::context_compaction::SKILL_SYNC_PREFIX;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use webagent_capability_contracts::{Guidance, GuidanceKind};

/// Store key of a session's frozen skill texts.
pub fn key(session: &str) -> String {
    format!("skill_sync:{session}")
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    /// The text each prompt-mode skill carries in the instructions.
    pub prompt: BTreeMap<String, String>,
    /// The latest text the history gave the model for a skill (a later load or diff).
    pub delivered: BTreeMap<String, String>,
    /// Frozen skill ids in instruction order, so a removed skill keeps its place.
    #[serde(default)]
    pub order: Vec<String>,
    /// Skills the history has told the model are removed.
    #[serde(default)]
    pub removed: BTreeSet<String>,
}

/// Apply `state` to this step's guidance: prompt-mode skills keep their frozen text, and one
/// not frozen stays out of the instructions (its text is in the history, or waits for the
/// next turn). With no state yet, the current texts are frozen. At `turn_start`, returns the
/// exchanges to append to the history for new and changed skills, with call ids from `stamp`.
/// The bool says whether `state` changed and needs saving.
pub fn apply(
    guidance: &mut Vec<Guidance>,
    state: &mut Option<State>,
    turn_start: bool,
    stamp: &str,
) -> (Vec<Value>, bool) {
    let Some(frozen) = state else {
        let natural = guidance.iter().filter(|block| block.natural);
        *state = Some(State {
            prompt: natural
                .clone()
                .map(|block| (block.id.clone(), block.body.clone()))
                .collect(),
            delivered: BTreeMap::new(),
            order: natural.map(|block| block.id.clone()).collect(),
            removed: BTreeSet::new(),
        });
        return (Vec::new(), true);
    };
    let mut rows = Vec::new();
    if turn_start {
        for block in guidance.iter().filter(|block| block.natural) {
            // A skill switched back on after its removal is read again in full.
            let restored = frozen.removed.remove(&block.id);
            let seen = frozen
                .delivered
                .get(&block.id)
                .or_else(|| frozen.prompt.get(&block.id))
                .filter(|_| !restored);
            let (status, text) = match seen {
                Some(old) if *old == block.body => continue,
                Some(old) => match diff(old, &block.body) {
                    Some(patch) => ("updated", patch),
                    None => ("loaded", block.body.clone()),
                },
                None => ("loaded", block.body.clone()),
            };
            let call_id = format!("{SKILL_SYNC_PREFIX}{stamp}-{}", rows.len() / 2);
            rows.extend(exchange(&block.id, status, text, &call_id));
            frozen
                .delivered
                .insert(block.id.clone(), block.body.clone());
        }
        let current = guidance
            .iter()
            .filter(|block| block.natural)
            .map(|block| block.id.as_str())
            .collect::<BTreeSet<_>>();
        let gone = frozen
            .prompt
            .keys()
            .chain(frozen.delivered.keys())
            .filter(|id| !current.contains(id.as_str()) && !frozen.removed.contains(*id))
            .cloned()
            .collect::<BTreeSet<_>>();
        for id in gone {
            let call_id = format!("{SKILL_SYNC_PREFIX}{stamp}-{}", rows.len() / 2);
            rows.extend(exchange(&id, "removed", String::new(), &call_id));
            frozen.removed.insert(id);
        }
    }
    guidance.retain_mut(|block| {
        if !block.natural {
            return true;
        }
        match frozen.prompt.get(&block.id) {
            Some(text) => {
                block.body.clone_from(text);
                true
            }
            None => false,
        }
    });
    // A frozen skill no longer offered keeps its text and place until the next major reorder.
    let rank = |id: &str| frozen.order.iter().position(|known| known == id);
    for id in &frozen.order {
        if guidance
            .iter()
            .any(|block| block.natural && block.id == *id)
        {
            continue;
        }
        let (Some(text), Some(own)) = (frozen.prompt.get(id), rank(id)) else {
            continue;
        };
        let at = guidance
            .iter()
            .position(|block| block.natural && rank(&block.id).is_some_and(|other| other > own))
            .or_else(|| {
                guidance
                    .iter()
                    .rposition(|block| block.natural)
                    .map(|last| last + 1)
            })
            .unwrap_or(guidance.len());
        guidance.insert(
            at,
            Guidance {
                id: id.clone(),
                kind: kind_of(id),
                body: text.clone(),
                selected: false,
                natural: true,
            },
        );
    }
    let changed = !rows.is_empty();
    (rows, changed)
}

/// The guidance kind named by a skill id's first part (`tool:ability:skill`).
fn kind_of(id: &str) -> GuidanceKind {
    match id.split(':').next() {
        Some("ability") => GuidanceKind::Ability,
        Some("selectable") => GuidanceKind::Selectable,
        Some("own") => GuidanceKind::Own,
        _ => GuidanceKind::Tool,
    }
}

/// A `load_skill` call and its result, shaped like the model's own call.
fn exchange(id: &str, status: &str, text: String, call_id: &str) -> [Value; 2] {
    let mut parts = id.splitn(3, ':');
    let kind = parts.next().unwrap_or_default();
    let ability = parts.next().unwrap_or_default();
    let skill = parts.next().unwrap_or(ability);
    let message = match status {
        "updated" => {
            "This skill changed on the ability page. text is a diff against the earlier text of \
             this skill in this conversation: lines starting - were removed, + were added; apply \
             it to read the current version."
        }
        "removed" => {
            "This skill was switched off on the ability page. It no longer applies: stop \
             following it, even where its text still appears earlier in this conversation."
        }
        _ => "Loaded on the ability page for this conversation; its text follows.",
    };
    let arguments = json!({"ability_id":ability,"kind":kind,"skill_id":skill}).to_string();
    let mut result = json!({"status":status,"ability_id":ability,"kind":kind,"skill_id":skill,
        "source":"ability_page","message":message});
    if status != "removed" {
        result["text"] = json!(text);
    }
    let output = json!({"status":"success","output":result});
    [
        json!({"type":"function_call","call_id":call_id,"name":"load_skill","arguments":arguments}),
        json!({"type":"function_call_output","call_id":call_id,"output":output.to_string()}),
    ]
}

/// Largest line-count product compared; a bigger change is sent whole.
const DIFF_CELLS: usize = 4_000_000;
/// Unchanged lines shown around each change.
const CONTEXT: usize = 2;

/// A unified-style line diff from `old` to `new` (`@@ -line +line @@` hunks with two lines
/// of context), or `None` when the texts are too large to compare or the diff is no smaller
/// than the new text.
pub fn diff(old: &str, new: &str) -> Option<String> {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    if a.len().saturating_mul(b.len()) > DIFF_CELLS {
        return None;
    }
    // Longest common subsequence lengths from each position to the end.
    let mut table = vec![vec![0u32; b.len() + 1]; a.len() + 1];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            table[i][j] = if a[i] == b[j] {
                table[i + 1][j + 1] + 1
            } else {
                table[i + 1][j].max(table[i][j + 1])
            };
        }
    }
    // Each operation: (sign, old line index, new line index, text).
    let mut ops = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            ops.push((' ', i, j, a[i]));
            i += 1;
            j += 1;
        } else if i < a.len() && (j == b.len() || table[i + 1][j] >= table[i][j + 1]) {
            ops.push(('-', i, j, a[i]));
            i += 1;
        } else {
            ops.push(('+', i, j, b[j]));
            j += 1;
        }
    }
    let changed = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| op.0 != ' ')
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    if changed.is_empty() {
        return None;
    }
    let mut shown = vec![false; ops.len()];
    for index in changed {
        let end = (index + CONTEXT + 1).min(ops.len());
        shown[index.saturating_sub(CONTEXT)..end].fill(true);
    }
    let mut out = String::new();
    for (index, (sign, old_line, new_line, text)) in ops.iter().enumerate() {
        if !shown[index] {
            continue;
        }
        if index == 0 || !shown[index - 1] {
            out.push_str(&format!("@@ -{} +{} @@\n", old_line + 1, new_line + 1));
        }
        out.push(*sign);
        out.push_str(text);
        out.push('\n');
    }
    (out.len() < new.len()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use webagent_capability_contracts::GuidanceKind;

    fn block(id: &str, body: &str, natural: bool) -> Guidance {
        Guidance {
            id: id.into(),
            kind: GuidanceKind::Tool,
            body: body.into(),
            selected: false,
            natural,
        }
    }

    fn long(change: &str) -> String {
        (0..40)
            .map(|n| {
                if n == 20 {
                    change.to_owned()
                } else {
                    format!("line {n}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The first call freezes the prompt-mode texts and adds nothing to the history.
    #[test]
    fn the_first_call_freezes_the_current_texts() {
        let mut state = None;
        let mut guidance = vec![block("tool:a:x", "X", true), block("tool:a:y", "Y", false)];
        let (rows, changed) = apply(&mut guidance, &mut state, true, "r");
        assert!(rows.is_empty() && changed);
        assert_eq!(guidance.len(), 2);
        assert_eq!(
            state.unwrap().prompt.keys().collect::<Vec<_>>(),
            ["tool:a:x"]
        );
    }

    /// A new skill joins the history as a load and stays out of the instructions; a changed
    /// one arrives as a diff while the instructions keep its frozen text.
    #[test]
    fn new_skills_load_into_history_and_changes_arrive_as_diffs() {
        let mut state = None;
        let mut guidance = vec![block("tool:a:x", &long("old"), true)];
        apply(&mut guidance, &mut state, true, "r1");
        let mut guidance = vec![
            block("tool:a:x", &long("new"), true),
            block("selectable:a:z", "Z", true),
        ];
        let (rows, changed) = apply(&mut guidance, &mut state, true, "r2");
        assert!(changed);
        assert_eq!(rows.len(), 4);
        let result = |row: &Value| {
            serde_json::from_str::<Value>(row["output"].as_str().unwrap()).unwrap()["output"]
                .clone()
        };
        let update = result(&rows[1]);
        assert_eq!(update["status"], "updated");
        assert!(update["text"].as_str().unwrap().contains("-old\n+new"));
        let load = result(&rows[3]);
        assert_eq!(
            (load["status"].as_str(), load["text"].as_str()),
            (Some("loaded"), Some("Z"))
        );
        assert_eq!(load["kind"], "selectable");
        assert!(rows[0]["call_id"]
            .as_str()
            .unwrap()
            .starts_with(SKILL_SYNC_PREFIX));
        // Instructions: the frozen text only; the new skill is in the history.
        assert_eq!(guidance.len(), 1);
        assert_eq!(guidance[0].body, long("old"));
        // Unchanged since: nothing more.
        let mut guidance = vec![
            block("tool:a:x", &long("new"), true),
            block("selectable:a:z", "Z", true),
        ];
        assert!(apply(&mut guidance, &mut state, true, "r3").0.is_empty());
    }

    /// Mid-run steps add nothing; the change waits for the next turn.
    #[test]
    fn changes_wait_for_the_next_turn() {
        let mut state = None;
        apply(
            &mut vec![block("tool:a:x", "X", true)],
            &mut state,
            true,
            "r1",
        );
        let mut guidance = vec![block("tool:a:x", "X2", true), block("tool:a:y", "Y", true)];
        let (rows, changed) = apply(&mut guidance, &mut state, false, "r1");
        assert!(rows.is_empty() && !changed);
        assert_eq!(guidance.len(), 1);
        assert_eq!(guidance[0].body, "X");
    }

    /// A skill switched off keeps its frozen text and place in the instructions, and the
    /// history says once that it no longer applies; switched back on, it is read again.
    #[test]
    fn removed_skills_stay_in_the_instructions_and_are_announced_once() {
        let mut state = None;
        let all = || {
            vec![
                block("tool:a:x", "X", true),
                block("tool:a:y", "Y", true),
                block("tool:a:z", "Z", true),
            ]
        };
        apply(&mut all(), &mut state, true, "r1");
        let mut guidance = vec![block("tool:a:x", "X", true), block("tool:a:z", "Z", true)];
        let (rows, changed) = apply(&mut guidance, &mut state, true, "r2");
        assert!(changed);
        assert_eq!(rows.len(), 2);
        let result = serde_json::from_str::<Value>(rows[1]["output"].as_str().unwrap()).unwrap();
        assert_eq!(result["output"]["status"], "removed");
        assert_eq!(result["output"]["skill_id"], "y");
        assert!(result["output"]["text"].is_null());
        let ids = guidance.iter().map(|b| b.id.as_str()).collect::<Vec<_>>();
        assert_eq!(ids, ["tool:a:x", "tool:a:y", "tool:a:z"]);
        assert_eq!(guidance[1].body, "Y");
        // Announced once.
        let mut guidance = vec![block("tool:a:x", "X", true), block("tool:a:z", "Z", true)];
        assert!(apply(&mut guidance, &mut state, true, "r3").0.is_empty());
        // Back on: loaded again in full.
        let (rows, _) = apply(&mut all(), &mut state, true, "r4");
        let result = serde_json::from_str::<Value>(rows[1]["output"].as_str().unwrap()).unwrap();
        assert_eq!(result["output"]["status"], "loaded");
        assert_eq!(result["output"]["text"], "Y");
    }

    #[test]
    fn diff_shows_hunks_with_context() {
        let patch = diff(&long("old"), &long("new")).unwrap();
        assert_eq!(
            patch,
            "@@ -19 +19 @@\n line 18\n line 19\n-old\n+new\n line 21\n line 22\n"
        );
        assert!(diff("a", "a").is_none());
    }
}
