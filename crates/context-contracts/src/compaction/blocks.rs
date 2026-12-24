//! Block compaction: split a fold's source into blocks that each fit a summary model's
//! window, and the prompts for summarizing a block and merging block summaries. Pure: the
//! engine owns the model calls.
use super::{call_id, encoded_len, is_user, Config, Plan};
use anyhow::Result;
use serde_json::Value;
use std::collections::HashSet;

/// Most merge rounds a blocked fold runs to bring the joined summaries under the target.
pub const MAX_MERGE_ROUNDS: usize = 3;
/// Smallest text a trim keeps of one string, so a cut step still reads start and end.
const MIN_KEPT_BYTES: usize = 256;

/// One block of a blocked fold: items `start..end` of the summarized source, as sent
/// (an oversized step's text trimmed, never a critical one).
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub start: usize,
    pub end: usize,
    pub items: Vec<Value>,
}

/// Indices where a new step may start: no tool call is left open, so a `function_call` and
/// its `function_call_output` (parallel calls included) always share a step.
fn step_starts(items: &[Value]) -> Vec<usize> {
    let mut open = HashSet::new();
    let mut starts = Vec::new();
    for (index, item) in items.iter().enumerate() {
        if open.is_empty() {
            starts.push(index);
        }
        match item["type"].as_str() {
            Some("function_call") => {
                open.extend(call_id(item).map(str::to_owned));
            }
            Some("function_call_output") => {
                if let Some(id) = call_id(item) {
                    open.remove(id);
                }
            }
            _ => {}
        }
    }
    starts
}

/// Split `items` into blocks whose serialized size fits `budget` bytes. Cuts fall at the
/// nearest completed run (a user message starts one); a run larger than a block is cut at
/// step edges; a step larger than a block is trimmed in the middle with a marker, unless
/// `critical` holds for one of its items, which then stays whole in its own block.
pub fn split(
    items: &[Value],
    budget: usize,
    critical: impl Fn(&Value) -> bool,
) -> Result<Vec<Block>> {
    let sizes = items.iter().map(encoded_len).collect::<Result<Vec<_>>>()?;
    let size = |start: usize, end: usize| -> usize { sizes[start..end].iter().sum() };
    let steps = step_starts(items);
    // Run starts are step starts at a user message (and the first step).
    let runs: Vec<usize> = steps
        .iter()
        .copied()
        .filter(|&index| index == 0 || is_user(&items[index]))
        .collect();
    let edges = |starts: &[usize]| -> Vec<(usize, usize)> {
        starts
            .iter()
            .enumerate()
            .map(|(i, &start)| (start, starts.get(i + 1).copied().unwrap_or(items.len())))
            .collect()
    };
    // Spans in order: whole runs that fit, else the run's steps.
    let mut spans = Vec::new();
    for (start, end) in edges(&runs) {
        if size(start, end) <= budget {
            spans.push((start, end));
        } else {
            let inner: Vec<usize> = steps
                .iter()
                .copied()
                .filter(|&s| s >= start && s < end)
                .collect();
            spans.extend(edges(&inner));
        }
    }
    let mut blocks: Vec<Block> = Vec::new();
    let mut current: Option<(usize, usize)> = None;
    let flush = |blocks: &mut Vec<Block>, span: (usize, usize)| {
        blocks.push(Block {
            start: span.0,
            end: span.1,
            items: items[span.0..span.1].to_vec(),
        });
    };
    for (start, end) in spans {
        if let Some((open, close)) = current {
            if size(open, end) <= budget {
                current = Some((open, end));
                continue;
            }
            flush(&mut blocks, (open, close));
            current = None;
        }
        if size(start, end) <= budget {
            current = Some((start, end));
            continue;
        }
        // One step larger than a block: trim it, or keep a critical step whole.
        let mut block = Block {
            start,
            end,
            items: items[start..end].to_vec(),
        };
        if !block.items.iter().any(&critical) {
            trim_to(&mut block.items, budget)?;
        }
        blocks.push(block);
    }
    if let Some(span) = current {
        flush(&mut blocks, span);
    }
    Ok(blocks)
}

/// Cut the middle of the longest strings in `items` until they serialize within `budget`,
/// keeping each string's start and end around a "[… N bytes cut …]" marker.
fn trim_to(items: &mut [Value], budget: usize) -> Result<()> {
    for _ in 0..64 {
        let total: usize = items.iter().map(encoded_len).sum::<Result<usize>>()?;
        if total <= budget {
            break;
        }
        let Some(text) = items
            .iter_mut()
            .filter_map(longest_string)
            .max_by_key(|s| s.len())
        else {
            break;
        };
        if text.len() <= MIN_KEPT_BYTES * 2 {
            break;
        }
        // Escaping can make the serialized excess larger than the text cut; the loop repeats.
        let excess = total - budget;
        let keep = text
            .len()
            .saturating_sub(excess + 64)
            .max(MIN_KEPT_BYTES * 2);
        *text = cut_middle(text, keep);
    }
    Ok(())
}

/// The longest string anywhere inside `value`.
fn longest_string(value: &mut Value) -> Option<&mut String> {
    match value {
        Value::String(text) => Some(text),
        Value::Array(items) => items
            .iter_mut()
            .filter_map(longest_string)
            .max_by_key(|s| s.len()),
        Value::Object(map) => map
            .values_mut()
            .filter_map(longest_string)
            .max_by_key(|s| s.len()),
        _ => None,
    }
}

/// `text` shortened to about `keep` bytes: its start and end with the cut marked.
fn cut_middle(text: &str, keep: usize) -> String {
    let floor = |mut at: usize| {
        while !text.is_char_boundary(at) {
            at -= 1;
        }
        at
    };
    let head = floor(keep / 2);
    let tail = floor(text.len() - keep / 2).max(head);
    let cut = tail - head;
    format!("{}[… {cut} bytes cut …]{}", &text[..head], &text[tail..])
}

impl Config {
    /// The summary prompt for one block of `plan`'s fold, in the plan's prompt format and
    /// labelled with its position so the merge keeps the order.
    pub fn block_prompt_for(
        &self,
        plan: &Plan,
        block: &Block,
        index: usize,
        count: usize,
    ) -> Result<String> {
        let (template, tokens) = self.template(plan);
        let prompt = self.render(template, tokens, &block.items, false)?;
        Ok(format!(
            "This is part {} of {count} of the history to summarize (items {}-{}); summarize \
             only this part.\n\n{prompt}",
            index + 1,
            block.start,
            block.end.saturating_sub(1)
        ))
    }

    /// The prompt merging ordered block `summaries` into one summary in the same format, or
    /// shortening a single one; `limit` is the plan's `summary_limit`.
    pub fn merge_prompt(&self, summaries: &[String], limit: usize) -> String {
        // `limit` is in bytes: a text in Cyrillic, say, holds about half as many characters.
        let bytes: usize = summaries.iter().map(String::len).sum();
        let length: usize = summaries.iter().map(|text| text.chars().count()).sum();
        let characters =
            (limit * length / bytes.max(1)).min(self.summary_tokens * self.characters_per_token);
        if let [summary] = summaries {
            return format!(
                "This summary of a conversation is {} characters, too long to keep. Rewrite it \
                 in fewer than {characters} characters, in the same sections: keep every user \
                 instruction, decision, exact detail and open item, and shorten or drop \
                 narration and anything a later step does not need. Return only the \
                 summary.\n\n{summary}",
                length
            );
        }
        let parts = summaries
            .iter()
            .enumerate()
            .map(|(i, text)| format!("--- Part {} of {} ---\n{text}", i + 1, summaries.len()))
            .collect::<Vec<_>>()
            .join("\n\n");
        format!(
            "These are summaries of consecutive parts of one conversation, oldest first. Merge \
             them into one summary in the same format, under {characters} characters, keeping \
             the order of events and every open task, decision and fact still needed.\n\n{parts}"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn user(text: &str) -> Value {
        json!({"role":"user","content":text})
    }
    fn assistant(text: &str) -> Value {
        json!({"role":"assistant","content":text})
    }
    fn call(id: &str, name: &str) -> Value {
        json!({"type":"function_call","call_id":id,"name":name,"arguments":"{}"})
    }
    fn output(id: &str, text: &str) -> Value {
        json!({"type":"function_call_output","call_id":id,"output":text})
    }
    fn bytes(items: &[Value]) -> usize {
        items.iter().map(|item| encoded_len(item).unwrap()).sum()
    }
    fn none(_: &Value) -> bool {
        false
    }

    /// Every block fits the budget, and the blocks cover the items in order.
    #[test]
    fn blocks_fit_budget_in_order() {
        let items: Vec<Value> = (0..20)
            .flat_map(|i| [user(&format!("q{i} {}", "x".repeat(100))), assistant("a")])
            .collect();
        let blocks = split(&items, 600, none).unwrap();
        assert!(blocks.len() > 1);
        let mut next = 0;
        for block in &blocks {
            assert_eq!(block.start, next);
            assert!(bytes(&block.items) <= 600);
            assert_eq!(block.items, items[block.start..block.end]);
            next = block.end;
        }
        assert_eq!(next, items.len());
    }

    /// Cuts fall at run starts (user messages) when whole runs fit.
    #[test]
    fn cuts_snap_to_runs() {
        let items = vec![
            user("one"),
            assistant(&"a".repeat(200)),
            user("two"),
            assistant(&"b".repeat(200)),
        ];
        let run = bytes(&items[..2]);
        let blocks = split(&items, run + 10, none).unwrap();
        assert_eq!(
            blocks.iter().map(|b| (b.start, b.end)).collect::<Vec<_>>(),
            vec![(0, 2), (2, 4)]
        );
    }

    /// A run larger than a block is cut at step edges; a call stays with its output.
    #[test]
    fn long_run_cuts_at_steps_keeping_pairs() {
        let items = vec![
            user("task"),
            call("c1", "file_read"),
            output("c1", &"r".repeat(300)),
            call("c2", "file_read"),
            call("c3", "file_read"),
            output("c2", &"s".repeat(150)),
            output("c3", &"t".repeat(150)),
            assistant("done"),
        ];
        let blocks = split(&items, 520, none).unwrap();
        assert!(blocks.len() > 1);
        for block in &blocks {
            let calls: HashSet<_> = block
                .items
                .iter()
                .filter(|i| i["type"] == "function_call")
                .filter_map(call_id)
                .collect();
            let outputs: HashSet<_> = block
                .items
                .iter()
                .filter(|i| i["type"] == "function_call_output")
                .filter_map(call_id)
                .collect();
            assert_eq!(calls, outputs, "block {}..{}", block.start, block.end);
        }
        assert_eq!(blocks.last().unwrap().end, items.len());
    }

    /// A single step larger than a block keeps its start and end around a marker.
    #[test]
    fn oversized_step_is_trimmed_with_marker() {
        let text = format!("{}{}{}", "B".repeat(100), "m".repeat(5000), "E".repeat(100));
        let items = vec![user("q"), call("c", "x"), output("c", &text)];
        let blocks = split(&items, 1200, none).unwrap();
        let trimmed = blocks
            .iter()
            .flat_map(|b| &b.items)
            .find(|i| i["type"] == "function_call_output")
            .unwrap();
        let kept = trimmed["output"].as_str().unwrap();
        assert!(kept.starts_with("BBBB") && kept.ends_with("EEEE"));
        assert!(kept.contains("bytes cut"));
        assert!(blocks.iter().all(|b| bytes(&b.items) <= 1200));
    }

    /// A critical step is never trimmed: its block stays oversized instead.
    #[test]
    fn critical_step_is_never_trimmed() {
        let items = vec![
            user("q"),
            call("c", "send_email"),
            output("c", &"z".repeat(4000)),
        ];
        let blocks = split(&items, 1200, |item| item["name"] == "send_email").unwrap();
        let step = blocks.iter().find(|b| b.start <= 1 && b.end > 2).unwrap();
        assert_eq!(step.items, items[step.start..step.end]);
    }

    /// The merge prompt keeps the parts in order.
    #[test]
    fn merge_prompt_keeps_order() {
        let config: Config = serde_json::from_value(json!({
            "schema_version": 1, "trigger_tokens": 10000, "tail_tokens": 40, "summary_tokens": 20,
            "characters_per_token": 4, "summary_reserve_bytes": 300, "max_source_bytes": 9000,
            "max_summary_bytes": 300, "summary_prefix": "S:\n", "active_summary_prefix": "A:\n",
            "summary_prompt": "Summarize under {summary_characters} characters: {source}"
        }))
        .unwrap();
        let prompt = config.merge_prompt(&["first".into(), "second".into()], 70);
        assert!(prompt.find("first").unwrap() < prompt.find("second").unwrap());
        assert!(prompt.contains("Part 2 of 2"));
        assert!(prompt.contains("under 70 characters"));
        // One summary is only shortened.
        let prompt = config.merge_prompt(&["first".into()], 70);
        assert!(prompt.contains("fewer than 70 characters") && prompt.ends_with("first"));
        assert!(!prompt.contains("Part 1"));
        // Two bytes per character: half the limit.
        let prompt = config.merge_prompt(&["привет".into()], 70);
        assert!(prompt.contains("fewer than 35 characters"), "{prompt}");
    }
}
