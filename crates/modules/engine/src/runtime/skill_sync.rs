//! Ability-page skill changes reach a chat as history, not as rewritten instructions.
//!
//! The instructions keep each prompt-mode skill's text as it was at the session's first call
//! or last major reorder, so the provider's cached prefix stays valid. At the start of the
//! next turn a skill newly loaded on the ability page joins the history as a `load_skill`
//! exchange with its text, and a changed one as an `updated` exchange whose text is a diff
//! against the text the model last read. A major reorder clears the state, and the next call
//! freezes the current texts again.
use crate::context_compaction::SKILL_SYNC_PREFIX;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use webagent_capability_contracts::Guidance;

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
        let prompt = guidance
            .iter()
            .filter(|block| block.natural)
            .map(|block| (block.id.clone(), block.body.clone()))
            .collect();
        *state = Some(State {
            prompt,
            delivered: BTreeMap::new(),
        });
        return (Vec::new(), true);
    };
    let mut rows = Vec::new();
    if turn_start {
        for block in guidance.iter().filter(|block| block.natural) {
            let seen = frozen
                .delivered
                .get(&block.id)
                .or_else(|| frozen.prompt.get(&block.id));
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
    let changed = !rows.is_empty();
    (rows, changed)
}

/// A `load_skill` call and its result, shaped like the model's own call.
fn exchange(id: &str, status: &str, text: String, call_id: &str) -> [Value; 2] {
    let mut parts = id.splitn(3, ':');
    let kind = parts.next().unwrap_or_default();
    let ability = parts.next().unwrap_or_default();
    let skill = parts.next().unwrap_or(ability);
    let message = if status == "updated" {
        "This skill changed on the ability page. text is a diff against the earlier text of \
         this skill in this conversation: lines starting - were removed, + were added; apply it \
         to read the current version."
    } else {
        "Loaded on the ability page for this conversation; its text follows."
    };
    let arguments = json!({"ability_id":ability,"kind":kind,"skill_id":skill}).to_string();
    let output = json!({"status":"success","output":{"status":status,"ability_id":ability,
        "kind":kind,"skill_id":skill,"source":"ability_page","message":message,"text":text}});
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
        let mut guidance = vec![block("tool:a:x", &long("new"), true)];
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
