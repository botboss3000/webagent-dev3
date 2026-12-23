//! The preview a commit shows for changed text: a bounded unified diff built from a line
//! LCS. Very large inputs fall back to a whole-file notice with counted lines, never matched.
use std::collections::HashMap;

/// The most lines compared per side; beyond it the preview reports whole blocks.
const MAX_LINES: usize = 2000;
/// Context lines kept around one change.
const CONTEXT: usize = 2;
/// The most preview bytes one commit result carries.
pub const MAX_PREVIEW_BYTES: usize = 32 * 1024;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Op {
    Equal(usize, usize),
    Remove(usize),
    Add(usize),
}

/// A unified-diff preview of `before` → `after` for `path`, cut at [`MAX_PREVIEW_BYTES`].
#[must_use]
pub fn preview(path: &str, before: &str, after: &str) -> String {
    let old: Vec<&str> = before.lines().collect();
    let new: Vec<&str> = after.lines().collect();
    let mut text = format!("--- a/{path}\n+++ b/{path}\n");
    if old.len() > MAX_LINES || new.len() > MAX_LINES {
        if old == new {
            return text;
        }
        let change = match counts(&old, &new) {
            (0, 0) => "lines moved".to_owned(),
            (added, removed) => format!("added {added}, removed {removed}"),
        };
        text.push_str(&format!(
            "@@ whole file @@ {change}; too large for a line preview\n"
        ));
        for line in new.iter().take(20) {
            text.push('+');
            text.push_str(line);
            text.push('\n');
        }
        return cut(text);
    }
    let ops = script(&old, &new);
    let changes: Vec<usize> = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| !matches!(op, Op::Equal(_, _)))
        .map(|(index, _)| index)
        .collect();
    if changes.is_empty() {
        return text;
    }
    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for index in changes {
        match hunks.last_mut() {
            Some((_, end)) if index <= *end + CONTEXT * 2 + 1 => *end = index,
            _ => hunks.push((index, index)),
        }
    }
    for (first, last) in hunks {
        let start = first.saturating_sub(CONTEXT);
        let end = (last + CONTEXT + 1).min(ops.len());
        let old_before = ops[..start]
            .iter()
            .map(|op| match op {
                Op::Equal(_, _) | Op::Remove(_) => 1,
                Op::Add(_) => 0,
            })
            .sum::<usize>();
        let new_before = ops[..start]
            .iter()
            .map(|op| match op {
                Op::Equal(_, _) | Op::Add(_) => 1,
                Op::Remove(_) => 0,
            })
            .sum::<usize>();
        let old_count = ops[start..end]
            .iter()
            .map(|op| match op {
                Op::Equal(_, _) | Op::Remove(_) => 1,
                Op::Add(_) => 0,
            })
            .sum::<usize>();
        let new_count = ops[start..end]
            .iter()
            .map(|op| match op {
                Op::Equal(_, _) | Op::Add(_) => 1,
                Op::Remove(_) => 0,
            })
            .sum::<usize>();
        text.push_str(&format!(
            "@@ -{},{} +{},{} @@\n",
            old_before + 1,
            old_count,
            new_before + 1,
            new_count
        ));
        for op in &ops[start..end] {
            let (mark, line) = match *op {
                Op::Equal(i, _) => (' ', old[i]),
                Op::Remove(i) => ('-', old[i]),
                Op::Add(j) => ('+', new[j]),
            };
            text.push(mark);
            text.push_str(line);
            text.push('\n');
        }
    }
    cut(text)
}

fn cut(mut text: String) -> String {
    if text.len() <= MAX_PREVIEW_BYTES {
        return text;
    }
    let mut end = MAX_PREVIEW_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push_str("\n… preview truncated\n");
    text
}

fn script(old: &[&str], new: &[&str]) -> Vec<Op> {
    let (n, m) = (old.len(), new.len());
    let mut dp = vec![vec![0u32; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if old[i] == new[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut ops = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if old[i] == new[j] {
            ops.push(Op::Equal(i, j));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            ops.push(Op::Remove(i));
            i += 1;
        } else {
            ops.push(Op::Add(j));
            j += 1;
        }
    }
    while i < n {
        ops.push(Op::Remove(i));
        i += 1;
    }
    while j < m {
        ops.push(Op::Add(j));
        j += 1;
    }
    ops
}

/// Lines `new` has more of than `old`, and the reverse, wherever they stand.
fn counts(old: &[&str], new: &[&str]) -> (usize, usize) {
    let mut left: HashMap<&str, usize> = HashMap::new();
    for line in old {
        *left.entry(line).or_default() += 1;
    }
    let mut kept = 0;
    for line in new {
        if let Some(count) = left.get_mut(line).filter(|count| **count > 0) {
            *count -= 1;
            kept += 1;
        }
    }
    (new.len() - kept, old.len() - kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unchanged_file_has_no_hunks() {
        assert_eq!(
            preview("a.txt", "a\nb\n", "a\nb\n"),
            "--- a/a.txt\n+++ b/a.txt\n"
        );
    }

    #[test]
    fn a_changed_line_appears_with_context_and_counts() {
        let before = "one\ntwo\nthree\nfour\nfive\n";
        let after = "one\ntwo\nTHREE\nfour\nfive\n";
        let text = preview("a.txt", before, after);
        assert!(text.contains("@@ -1,5 +1,5 @@"), "{text}");
        assert!(text.contains("-three"), "{text}");
        assert!(text.contains("+THREE"), "{text}");
        assert!(text.contains(" four"), "{text}");
    }

    #[test]
    fn added_and_deleted_lines_are_shown() {
        let added = preview("b.txt", "a\nb\n", "a\nnew\nb\n");
        assert!(added.contains("+new"), "{added}");
        let deleted = preview("c.txt", "a\nb\nc\n", "a\nc\n");
        assert!(deleted.contains("-b"), "{deleted}");
        assert!(deleted.contains("@@ -1,3 +1,2 @@"), "{deleted}");
    }

    #[test]
    fn a_large_file_falls_back_to_a_whole_file_notice() {
        let mut lines: Vec<String> = (0..200_000).map(|i| i.to_string()).collect();
        let before = lines.join("\n");
        assert!(!preview("big.txt", &before, &before).contains("@@"));
        lines.swap(10, 150_000);
        let moved = preview("big.txt", &before, &lines.join("\n"));
        assert!(moved.contains("@@ whole file @@ lines moved;"), "{moved}");
        lines[0] = "new".into();
        lines.push("7".into());
        let changed = preview("big.txt", &before, &lines.join("\n"));
        assert!(changed.contains("added 2, removed 1;"), "{changed}");
    }
}
