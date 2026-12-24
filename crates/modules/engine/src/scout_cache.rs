//! SCOUT-CACHE: recent Scout picks by the hash of the exact text they were made on
//! (`docs/scout.md`, Pick memory). In memory, per loop process, dropped by age, capacity and
//! restart. A repeated focused read of unchanged text skips the model call; changed text has
//! another hash and misses, so a pick is never applied to text it was not made on.
use crate::tools::scout::{Limits, Step};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use webagent_models::model_selection::{Catalog, ModelRole};

/// What a pick is remembered by: who asked, through which agent and tool, the text's SHA-256,
/// the focus (case and spacing do not matter), the limits that shape a pick (section sizes,
/// the Helper's text size, the confidence bar, the second pass, the text stand-in) and the models
/// that would pick ([`models`]), so a pick made before a change of either misses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    user: String,
    agent: String,
    tool: String,
    text_sha256: [u8; 32],
    focus: String,
    shape: [u64; 7],
    models: String,
}

/// A remembered pick: the line ranges and how they were chosen (a model step, never a search).
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub ranges: Vec<(usize, usize)>,
    pub step: Step,
    /// The chunk a second pass narrowed (`scout.refined_from`).
    pub refined_from: Option<(usize, usize)>,
}

/// The key of a read of `text` with `focus` by `user` through `agent`'s call `tool`, under `limits`
/// and with `models` ([`models`]) picking.
pub fn key(
    user: &str,
    agent: &str,
    tool: &str,
    text: &str,
    focus: &str,
    limits: &Limits,
    models: &str,
) -> Key {
    Key {
        user: user.to_owned(),
        agent: agent.to_owned(),
        tool: tool.to_owned(),
        text_sha256: Sha256::digest(text.as_bytes()).into(),
        focus: focus
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase(),
        shape: [
            limits.chunk_lines as u64,
            limits.window_lines as u64,
            limits.helper_chars as u64,
            limits.min_confidence.to_bits(),
            limits.refine_lines as u64,
            limits.refine_min_lines as u64,
            u64::from(limits.text_fallback),
        ],
        models: models.to_owned(),
    }
}

/// Which models would pick for `agent` now: its Scout model and its Helper's text model, each as
/// entry, entry revision and upstream model (`-` for none), so an administrator's change of
/// either misses the memory.
pub fn models(catalog: &Catalog, agent: &str) -> String {
    [ModelRole::Scout, ModelRole::Helper]
        .map(|role| {
            catalog
                .resolve_role(agent, role)
                .ok()
                .and_then(|plan| plan.candidates.into_iter().next())
                .map_or_else(
                    || "-".to_owned(),
                    |c| format!("{}@{}:{}", c.entry_id, c.entry_revision, c.upstream_model),
                )
        })
        .join("|")
}

type Entries = VecDeque<(Key, Instant, Pick)>;

static CACHE: LazyLock<Mutex<Entries>> = LazyLock::new(|| Mutex::new(VecDeque::new()));

fn find(entries: &Entries, key: &Key) -> Option<usize> {
    entries.iter().position(|(stored, _, _)| stored == key)
}

/// The pick remembered for `key` if it is younger than `ttl` (an older one is dropped).
pub fn get(key: &Key, now: Instant, ttl: Duration) -> Option<Pick> {
    get_in(
        &mut CACHE.lock().unwrap_or_else(|e| e.into_inner()),
        key,
        now,
        ttl,
    )
}

/// Remembers `pick` for `key` as the newest, keeping at most `capacity` (0: nothing is kept).
pub fn put(key: Key, pick: Pick, now: Instant, capacity: usize) {
    put_in(
        &mut CACHE.lock().unwrap_or_else(|e| e.into_inner()),
        key,
        pick,
        now,
        capacity,
    );
}

fn get_in(entries: &mut Entries, key: &Key, now: Instant, ttl: Duration) -> Option<Pick> {
    let at = find(entries, key)?;
    if now.saturating_duration_since(entries[at].1) > ttl {
        entries.remove(at);
        return None;
    }
    Some(entries[at].2.clone())
}

fn put_in(entries: &mut Entries, key: Key, pick: Pick, now: Instant, capacity: usize) {
    if let Some(at) = find(entries, &key) {
        entries.remove(at);
    }
    if capacity == 0 {
        return;
    }
    entries.push_back((key, now, pick));
    while entries.len() > capacity {
        entries.pop_front();
    }
}

/// Marks `content`, narrowed with a remembered pick, as `scout.cached`. Its `picked_by` stays the
/// step that first made the pick, so a Helper pick still tells the agent to read the lines again
/// before editing them.
pub fn mark(content: &mut Value) {
    if content["scout"].is_object() {
        content["scout"]["cached"] = json!(true);
    }
}

/// The Performance tracker counts a remembered pick as `cache`, whatever step first made it.
pub fn counted(event: &mut crate::scout_stats::Event, content: &Value) {
    if content["scout"]["cached"] == true {
        event.picked_by = "cache".to_owned();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(n: usize) -> Pick {
        Pick {
            ranges: vec![(n, n + 5)],
            step: Step::Decision {
                model: "m".into(),
                confidence: 0.9,
            },
            refined_from: None,
        }
    }

    #[test]
    fn a_repeat_with_the_same_text_hits_and_changed_text_misses() {
        let mut entries = Entries::new();
        let now = Instant::now();
        let ttl = Duration::from_secs(60);
        put_in(
            &mut entries,
            key(
                "u",
                "a",
                "shell",
                "line\nother",
                "errors",
                &Limits::default(),
                "m",
            ),
            pick(1),
            now,
            8,
        );
        assert_eq!(
            get_in(
                &mut entries,
                &key(
                    "u",
                    "a",
                    "shell",
                    "line\nother",
                    "errors",
                    &Limits::default(),
                    "m"
                ),
                now,
                ttl
            ),
            Some(pick(1))
        );
        assert_eq!(
            get_in(
                &mut entries,
                &key(
                    "u",
                    "a",
                    "shell",
                    "line\nothex",
                    "errors",
                    &Limits::default(),
                    "m"
                ),
                now,
                ttl
            ),
            None
        );
    }

    #[test]
    fn user_agent_tool_and_focus_are_part_of_the_key() {
        let base = key(
            "u",
            "a",
            "shell",
            "text",
            "Find  the Error",
            &Limits::default(),
            "m",
        );
        assert_eq!(
            base,
            key(
                "u",
                "a",
                "shell",
                "text",
                "find the error",
                &Limits::default(),
                "m"
            ),
            "case and spacing do not matter"
        );
        for other in [
            key(
                "v",
                "a",
                "shell",
                "text",
                "find the error",
                &Limits::default(),
                "m",
            ),
            key(
                "u",
                "b",
                "shell",
                "text",
                "find the error",
                &Limits::default(),
                "m",
            ),
            key(
                "u",
                "a",
                "web_read",
                "text",
                "find the error",
                &Limits::default(),
                "m",
            ),
            key(
                "u",
                "a",
                "shell",
                "text",
                "find the warning",
                &Limits::default(),
                "m",
            ),
        ] {
            assert_ne!(base, other);
        }
    }

    #[test]
    fn expired_entries_miss_and_capacity_drops_the_oldest() {
        let mut entries = Entries::new();
        let now = Instant::now();
        let ttl = Duration::from_secs(60);
        let k = |n: u8| {
            key(
                "u",
                "a",
                "shell",
                &n.to_string(),
                "f",
                &Limits::default(),
                "m",
            )
        };
        put_in(&mut entries, k(1), pick(1), now, 2);
        assert_eq!(
            get_in(&mut entries, &k(1), now + Duration::from_secs(61), ttl),
            None,
            "expired"
        );
        put_in(&mut entries, k(1), pick(1), now, 2);
        put_in(&mut entries, k(2), pick(2), now, 2);
        put_in(&mut entries, k(1), pick(1), now, 2);
        put_in(&mut entries, k(3), pick(3), now, 2);
        assert_eq!(
            get_in(&mut entries, &k(2), now, ttl),
            None,
            "the oldest went"
        );
        assert!(
            get_in(&mut entries, &k(1), now, ttl).is_some(),
            "a re-put entry is newest"
        );
        assert!(get_in(&mut entries, &k(3), now, ttl).is_some());
    }

    /// A pick made under other limits (a larger section size, a lower confidence bar) misses
    /// after an administrator changes them, so it can never exceed the new limits.
    #[test]
    fn a_pick_made_before_a_limit_change_misses() {
        let mut entries = Entries::new();
        let now = Instant::now();
        let ttl = Duration::from_secs(60);
        let before = Limits::default();
        put_in(
            &mut entries,
            key("u", "a", "shell", "t", "f", &before, "m"),
            pick(1),
            now,
            8,
        );
        for after in [
            Limits {
                chunk_lines: 20,
                ..before
            },
            Limits {
                window_lines: 60,
                ..before
            },
            Limits {
                helper_chars: 50_000,
                ..before
            },
            Limits {
                min_confidence: 0.8,
                ..before
            },
            Limits {
                refine_lines: 0,
                ..before
            },
            Limits {
                refine_min_lines: 40,
                ..before
            },
            Limits {
                text_fallback: false,
                ..before
            },
        ] {
            assert_eq!(
                get_in(
                    &mut entries,
                    &key("u", "a", "shell", "t", "f", &after, "m"),
                    now,
                    ttl
                ),
                None
            );
        }
        // Settings that do not shape a pick (time limits, the memory's own size) keep it.
        let same = Limits {
            decision_seconds: 30,
            cache_entries: 100,
            ..before
        };
        assert!(get_in(
            &mut entries,
            &key("u", "a", "shell", "t", "f", &same, "m"),
            now,
            ttl
        )
        .is_some());
    }

    /// A remembered Helper pick still says `helper` to the agent; only the tracker counts `cache`.
    #[test]
    fn a_remembered_pick_keeps_its_step_for_the_agent_and_counts_as_cache() {
        let scout =
            json!({"picked_by":"helper","model":"h","total_lines":100,"kept_lines":["3-4"]});
        let mut content = json!({"status":"success","output":"a\nb\n","scout":scout});
        let mut fresh = crate::tools::scout::measured("shell", &content, 900, 1).unwrap();
        counted(&mut fresh, &content);
        assert_eq!(fresh.picked_by, "helper", "a fresh pick counts as its step");
        mark(&mut content);
        assert_eq!(content["scout"]["picked_by"], "helper");
        assert_eq!(content["scout"]["cached"], true);
        let mut event = crate::tools::scout::measured("shell", &content, 900, 1).unwrap();
        counted(&mut event, &content);
        assert_eq!(event.picked_by, "cache");
        let mut plain = json!({"status":"success","output":"x"});
        mark(&mut plain);
        assert!(
            plain.get("scout").is_none(),
            "nothing is added to an unnarrowed result"
        );
    }

    /// SCOUT-MODELS: an administrator's change of the Scout or Helper model misses; an agent
    /// with neither picks as `-|-`.
    #[test]
    fn a_pick_made_by_other_models_misses() {
        let k = |models: &str| key("u", "a", "shell", "t", "f", &Limits::default(), models);
        assert_eq!(k("s@1:jev|h@1:kev"), k("s@1:jev|h@1:kev"));
        for other in ["s@2:jev|h@1:kev", "-|h@1:kev", "s@1:jev|h@1:laya"] {
            assert_ne!(k("s@1:jev|h@1:kev"), k(other), "{other}");
        }
        assert_eq!(models(&Catalog::default(), "a"), "-|-");
    }

    #[test]
    fn zero_capacity_stores_nothing() {
        let mut entries = Entries::new();
        let now = Instant::now();
        put_in(
            &mut entries,
            key("u", "a", "shell", "t", "f", &Limits::default(), "m"),
            pick(1),
            now,
            0,
        );
        assert!(entries.is_empty());
    }
}
