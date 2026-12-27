//! Bounded recall of this run's caller-owned, encrypted compaction sources.
//! The model cannot name another session or user; the segment must be listed
//! on the current session and match its durable source digest.
use crate::{Call, NativeHost};
use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use tokio_util::sync::CancellationToken;
use webagent_access::Permission;
use webagent_context::retention as tool_output;
use webagent_host_core::{digest, key, StoreCore};

const MAX_OUTPUT_BYTES: usize = 16 * 1024;
/// Segments per listing page; `offset_items` pages the newest-first list.
const LIST_PAGE: usize = 32;
/// Characters of item text shown around a search hit.
const EXCERPT_CHARS: usize = 300;
/// Search hits kept for ranking before the best `limit_items` are returned.
const MAX_CANDIDATES: usize = 200;
/// The compacted-recall tool name.
pub const TOOLS: &[&str] = &["recall_compacted"];
/// Whether `name` is the compacted-recall tool.
#[must_use]
pub fn owns(name: &str) -> bool {
    name == "recall_compacted"
}
fn default_limit() -> usize {
    10
}
fn default_chars() -> usize {
    4096
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {
    #[serde(default)]
    segment_id: Option<String>,
    #[serde(default)]
    offset_items: usize,
    #[serde(default = "default_limit")]
    limit_items: usize,
    #[serde(default)]
    tool_call_id: Option<String>,
    #[serde(default)]
    offset_chars: usize,
    #[serde(default = "default_chars")]
    limit_chars: usize,
    #[serde(default)]
    query: Option<String>,
}
/// Argument types of this family's tools, checked against their tool.json by the crate test.
pub const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] =
    &[webagent_abilities::argument_type!("recall_compacted", Args)];
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}
/// Refuses a recall selector that breaks a rule, naming the rule and the call that works.
fn validate(args: &Args) -> Result<()> {
    let problem = if !(1..=20).contains(&args.limit_items) || args.offset_items > 4096 {
        Some("limit_items must be 1-20 and offset_items at most 4096")
    } else if !(1..=4096).contains(&args.limit_chars) || args.offset_chars > 2_000_000 {
        Some("limit_chars must be 1-4096 and offset_chars at most 2000000")
    } else if args.segment_id.as_deref().is_some_and(|id| !valid_id(id))
        || args.tool_call_id.as_deref().is_some_and(|id| !valid_id(id))
    {
        Some("segment_id and tool_call_id are ids exactly as listed (letters, digits, - and _)")
    } else if args
        .query
        .as_deref()
        .is_some_and(|q| q.trim().is_empty() || q.chars().count() > 500)
    {
        Some("query must be 1-500 characters")
    } else if args.query.is_some()
        && (args.tool_call_id.is_some() || args.offset_items != 0 || args.offset_chars != 0)
    {
        Some("query takes no tool_call_id, offset_items or offset_chars; page a match with segment_id and offset_items set to its item_index")
    } else if args.segment_id.is_none() && args.tool_call_id.is_some() && args.offset_items != 0 {
        Some("tool_call_id pages by offset_chars, not offset_items")
    } else if args.tool_call_id.is_none() && args.segment_id.is_none() && args.offset_chars != 0 {
        Some("offset_chars needs a segment_id or tool_call_id")
    } else if args.segment_id.is_some() && args.offset_chars != 0 && args.limit_items != 1 {
        Some("offset_chars within a segment needs limit_items 1")
    } else {
        None
    };
    if let Some(problem) = problem {
        bail!("Invalid compacted segment selector: {problem}");
    }
    Ok(())
}
/// Run `id` from `store`.
async fn run(store: &StoreCore, id: &str) -> Result<Value> {
    store
        .get(&key("run", id))
        .await?
        .ok_or_else(|| anyhow!("Run not found"))
}
struct View {
    store: StoreCore,
    fingerprint: String,
}
async fn view(host: &dyn NativeHost, sid: &str, run_id: &str) -> Result<View> {
    if host.actor() != host.store().current_user_id() {
        bail!(
            "invalid_arguments: The compacted history belongs to the owner of this chat and is not \
             available to people who joined it."
        );
    }

    let agent = host.session_agent_id(sid).await?;
    let scoped = host.agent_store(&agent).await?;
    let run = run(&scoped, run_id).await?;
    if run["session_id"] != sid || run["agent_id"].as_str().unwrap_or("shared_default") != agent {
        bail!("Run does not belong to current session and agent");
    }
    let (revision, visibility, state) = host.scoped_ability_controls(&scoped, sid).await?;
    let mode = host.scoped_session_mode(&scoped, sid).await?;
    let access = host
        .scoped_live_access(&scoped, host.actor(), sid, &agent)
        .await?;
    if !access.admitted()
        || host
            .live_tool_decision(
                &access,
                "recall_compacted",
                &visibility,
                &state,
                &run["loaded_abilities"],
            )
            .permission
            == Permission::Off
    {
        bail!("Compacted recall unavailable under current access");
    }
    let fingerprint = digest(&json!([
        agent,
        revision,
        visibility,
        state,
        mode,
        run["loaded_abilities"],
        access.context_fingerprint(),
        host.abilities_version()
    ]));
    Ok(View {
        store: scoped,
        fingerprint,
    })
}
fn metadata(session: &Value) -> Result<Vec<Value>> {
    let Some(entries) = session.get("compaction_segments") else {
        return Ok(Vec::new());
    };
    let entries = entries
        .as_array()
        .context("Invalid compacted segment index")?;
    let mut found = HashSet::new();
    let mut output = Vec::new();
    for entry in entries {
        let id = entry["segment_id"]
            .as_str()
            .context("Invalid compacted segment ID")?;
        let digest = entry["source_digest"]
            .as_str()
            .context("Invalid compacted source digest")?;
        let count = entry["item_count"]
            .as_u64()
            .context("Invalid compacted item count")?;
        let created = entry["created_at"]
            .as_u64()
            .context("Invalid compacted creation time")?;
        if !valid_id(id)
            || digest.len() != 64
            || !digest.bytes().all(|b| b.is_ascii_hexdigit())
            || count > 1_000_000
            || !found.insert(id.to_owned())
        {
            bail!("Invalid compacted segment index");
        }
        output.push(json!({"segment_id":id,"source_digest":digest,
            "item_count":count,"created_at":created}));
    }
    Ok(output)
}
fn mask_guidance(source: &mut [Value]) {
    let mut sensitive_calls = HashSet::new();
    for item in source {
        if item["type"] == "function_call" {
            if matches!(
                item["name"].as_str(),
                Some("read_own_prompt" | "prompt_slot_read")
            ) {
                if let Some(id) = item["call_id"].as_str() {
                    sensitive_calls.insert(id.to_owned());
                }
            }
        } else if item["type"] == "function_call_output" {
            if item["call_id"]
                .as_str()
                .is_some_and(|id| sensitive_calls.remove(id))
            {
                item["output"] = json!({"status":"error","error_kind":"guidance_withheld",
                    "output":"Previously read prompt guidance is unavailable in compacted recall."})
                .to_string()
                .into();
            }
        }
        if let Some(object) = item.as_object_mut() {
            object.remove("deepseek_reasoning");
        }
    }
}
/// The verified, guidance-masked source of `record`, which must match its listed `entry`.
fn verified_source(record: &Value, entry: &Value, sid: &str, id: &str) -> Result<Vec<Value>> {
    if !matches!(record["schema_version"].as_u64(), Some(1 | 2))
        || record["session_id"] != sid
        || record["segment_id"] != id
        || record["source_digest"] != entry["source_digest"]
    {
        bail!("Compacted segment provenance conflict");
    }
    let mut source = record["source"]
        .as_array()
        .context("Compacted source unavailable")?
        .clone();
    if source.len() as u64 != entry["item_count"].as_u64().unwrap_or(u64::MAX)
        || digest(&source) != entry["source_digest"].as_str().unwrap_or("")
    {
        bail!("Compacted source digest conflict");
    }
    mask_guidance(&mut source);
    Ok(source)
}
fn segment_page(record: &Value, entry: &Value, sid: &str, args: &Args) -> Result<Value> {
    let id = args.segment_id.as_deref().context("Segment ID required")?;
    let source = verified_source(record, entry, sid, id)?;
    let total = source.len();
    if args.offset_items > total {
        bail!("Compacted item cursor exceeds source");
    }
    let end = args
        .offset_items
        .saturating_add(args.limit_items)
        .min(total);
    let items = source[args.offset_items..end]
        .iter()
        .filter(|item| item["type"] != "reasoning")
        .cloned()
        .collect::<Vec<_>>();
    let output = json!({"segment_id":id,"source_digest":entry["source_digest"],
        "source_kind":"compacted_provider_history","items":items,
        "offset_items":args.offset_items,"next_offset_items":end,"total_items":total,
        "has_more":end<total,"reasoning_included":false,"revocable_guidance_included":false});
    if args.limit_items == 1
        && items.len() == 1
        && (args.offset_chars > 0 || serde_json::to_vec(&output)?.len() > MAX_OUTPUT_BYTES)
    {
        let serialized = items[0].to_string();
        let total_chars = serialized.chars().count();
        if args.offset_chars > total_chars {
            bail!("Compacted character cursor exceeds item");
        }
        let content = serialized
            .chars()
            .skip(args.offset_chars)
            .take(args.limit_chars)
            .collect::<String>();
        let next = args.offset_chars + content.chars().count();
        return Ok(
            json!({"segment_id":id,"source_digest":entry["source_digest"],
            "source_kind":"compacted_item_page","item_index":args.offset_items,
            "content":content,"offset_chars":args.offset_chars,
            "next_offset_chars":next,"total_chars":total_chars,"has_more":next<total_chars,
            "reasoning_included":false,"revocable_guidance_included":false}),
        );
    }
    if serde_json::to_vec(&output)?.len() > MAX_OUTPUT_BYTES {
        bail!(
            "Compacted page exceeds 16 KiB; request fewer items: limit_items 1, then page that item with offset_chars and limit_chars"
        );
    }
    Ok(output)
}
/// One newest-first page of the segment index starting at `offset`.
fn list_page(entries: &[Value], offset: usize, note: Option<&str>) -> Value {
    let page = entries
        .iter()
        .rev()
        .skip(offset)
        .take(LIST_PAGE)
        .cloned()
        .collect::<Vec<_>>();
    let next = offset.saturating_add(page.len());
    json!({"segments":page,"count":page.len(),"total_segments":entries.len(),
        "offset_items":offset,"next_offset_items":next,"has_more":next<entries.len(),
        "source_kind":"current_session_compaction_index","note":note})
}
/// Lowercased distinct words of a search query.
fn query_words(query: &str) -> Vec<String> {
    let mut words = Vec::new();
    for word in query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
    {
        let word = word.to_lowercase();
        if !words.contains(&word) {
            words.push(word);
        }
    }
    words
}
/// Up to `EXCERPT_CHARS` characters of `text` around char index `hit`.
fn excerpt(text: &str, hit: usize) -> String {
    let start = hit.saturating_sub(EXCERPT_CHARS / 3);
    text.chars().skip(start).take(EXCERPT_CHARS).collect()
}
/// One search hit in one item: (words matched, item index, item summary).
fn item_hit(item: &Value, index: usize, words: &[String]) -> Option<(usize, Value)> {
    if item["type"] == "reasoning" {
        return None;
    }
    let text = match &item["content"] {
        Value::String(text) => text.clone(),
        Value::Null => item
            .get("output")
            .or_else(|| item.get("arguments"))
            .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
            .unwrap_or_else(|| item.to_string()),
        other => other.to_string(),
    };
    let lower = text.to_lowercase();
    let mut matched = 0;
    let mut first: Option<usize> = None;
    for word in words {
        if let Some(byte) = lower.find(word.as_str()) {
            matched += 1;
            first = Some(first.map_or(byte, |f| f.min(byte)));
        }
    }
    let first = first?;
    // Lowercasing can change lengths; fall back to the start when it does.
    let hit = if lower.chars().count() == text.chars().count() {
        lower[..first].chars().count()
    } else {
        0
    };
    Some((
        matched,
        json!({"item_index":index,"type":item["type"],"role":item["role"],
            "tool_name":item["name"],"excerpt":excerpt(&text, hit)}),
    ))
}
/// Search verified segments (newest first) for `words`; at most `limit` results.
fn search(segments: &[(String, Vec<Value>)], words: &[String], limit: usize) -> Result<Value> {
    let mut candidates = Vec::new();
    let mut truncated = false;
    'outer: for (rank, (id, source)) in segments.iter().enumerate() {
        for (index, item) in source.iter().enumerate() {
            if let Some((matched, mut hit)) = item_hit(item, index, words) {
                if candidates.len() >= MAX_CANDIDATES {
                    truncated = true;
                    break 'outer;
                }
                hit["segment_id"] = json!(id);
                hit["words_matched"] = json!(matched);
                candidates.push((matched, rank, index, hit));
            }
        }
    }
    let total = candidates.len();
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
    let mut matches = candidates
        .into_iter()
        .take(limit)
        .map(|c| c.3)
        .collect::<Vec<_>>();
    loop {
        let output = json!({"source_kind":"compacted_search","words":words,
            "matches":matches,"count":matches.len(),"total_matches":total,
            "candidates_truncated":truncated,"segments_searched":segments.len(),
            "reasoning_included":false,"revocable_guidance_included":false});
        if serde_json::to_vec(&output)?.len() <= MAX_OUTPUT_BYTES || matches.is_empty() {
            return Ok(output);
        }
        matches.pop();
    }
}
fn tool_result_page(record: &Value, call_id: &str, args: &Args) -> Result<Value> {
    if record["type"] != "function_call_output" || record["call_id"] != call_id {
        bail!("Tool result provenance conflict");
    }
    let raw = record["output"]
        .as_str()
        .context("Tool result unavailable")?;
    let total = raw.chars().count();
    if args.offset_chars > total {
        bail!("Tool result cursor exceeds source");
    }
    let text = raw
        .chars()
        .skip(args.offset_chars)
        .take(args.limit_chars)
        .collect::<String>();
    let next = args.offset_chars + text.chars().count();
    Ok(
        json!({"tool_call_id":call_id,"source_kind":"current_run_tool_result",
        "content":text,"offset_chars":args.offset_chars,"total_chars":total,
        "next_offset_chars":next,"has_more":next<total}),
    )
}
async fn work(host: &dyn NativeHost, sid: &str, run_id: &str, args: &Value) -> Result<Value> {
    let parsed: Args =
        serde_json::from_value(args.clone()).context("Invalid compacted recall arguments")?;
    validate(&parsed)?;
    let current = view(host, sid, run_id).await?;
    let session = current
        .store
        .get(&format!("session:{sid}"))
        .await?
        .context("Current session unavailable")?;
    let entries = metadata(&session)?;
    let segment_entry = parsed
        .segment_id
        .as_deref()
        .and_then(|id| entries.iter().find(|entry| entry["segment_id"] == id));
    let output = if let Some(query) = parsed.query.as_deref() {
        let words = query_words(query);
        if words.is_empty() {
            bail!("Search query has no words");
        }
        let mut segments = Vec::new();
        for entry in entries.iter().rev() {
            let id = entry["segment_id"].as_str().unwrap_or_default();
            if parsed.segment_id.as_deref().is_some_and(|want| want != id) {
                continue;
            }
            let record = current
                .store
                .get(&format!("compaction_segment:{sid}:{id}"))
                .await?
                .context("Compacted segment unavailable")?;
            segments.push((id.to_owned(), verified_source(&record, entry, sid, id)?));
        }
        if parsed.segment_id.is_some() && segments.is_empty() {
            list_page(&entries, 0, Some("Supplied selectors matched nothing."))
        } else {
            search(&segments, &words, parsed.limit_items)?
        }
    } else if let Some(entry) = segment_entry {
        let id = parsed.segment_id.as_deref().unwrap();
        let record = current
            .store
            .get(&format!("compaction_segment:{sid}:{id}"))
            .await?
            .context("Compacted segment unavailable")?;
        segment_page(&record, entry, sid, &parsed)?
    } else if let Some(call_id) = parsed.tool_call_id.as_deref() {
        let run = run(&current.store, run_id).await?;
        // Origin comes from the session-owned retention ledger, never a model-supplied run ID.
        let known = tool_output::origin_run_id(&run, call_id);
        let discovered = if known.is_none() {
            host.tool_result_origin(&current.store, sid, call_id)
                .await?
        } else {
            None
        };
        let origin = known
            .or_else(|| discovered.as_ref().map(|(id, _)| id.as_str()))
            .unwrap_or(run_id);
        let origin_run = self::run(&current.store, origin).await?;
        if origin_run["session_id"] != sid || origin_run["agent_id"] != run["agent_id"] {
            bail!("Tool recall origin is unavailable");
        }
        let name = host
            .tool_call_name(&current.store, sid, origin, call_id)
            .await?;
        let permitted = name.as_deref().is_some_and(|name| {
            tool_output::eligible(name)
                || run["tool_result_projection"]["origins"][call_id]["tool"] == name
        });
        let result = if permitted {
            let name = name.as_deref().unwrap();
            let agent = host.scoped_session_agent_id(&current.store, sid).await?;
            let (_, visibility, state) = host.scoped_ability_controls(&current.store, sid).await?;
            let access = host
                .scoped_live_access(&current.store, host.actor(), sid, &agent)
                .await?;
            if host
                .live_tool_decision(&access, name, &visibility, &state, &run["loaded_abilities"])
                .permission
                != Permission::Off
            {
                if let Some(record) = host
                    .tool_result(&current.store, sid, origin, call_id)
                    .await?
                {
                    let raw = record["output"]
                        .as_str()
                        .context("Tool result unavailable")?;
                    if origin != run_id
                        && discovered.is_none()
                        && !tool_output::verify_origin_output(&run, call_id, name, raw)
                    {
                        bail!("Archived tool result does not match retained provenance");
                    }
                    Some(tool_result_page(&record, call_id, &parsed)?)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        result
            .unwrap_or_else(|| list_page(&entries, 0, Some("Supplied selectors matched nothing.")))
    } else if parsed.segment_id.is_some() {
        list_page(&entries, 0, Some("Supplied selectors matched nothing."))
    } else {
        list_page(&entries, parsed.offset_items, None)
    };
    if serde_json::to_vec(&output)?.len() > MAX_OUTPUT_BYTES {
        bail!("Compacted segment list exceeds 16 KiB");
    }
    if view(host, sid, run_id).await?.fingerprint != current.fingerprint {
        bail!("Compacted recall access changed during read");
    }
    // A concurrent compaction may replace the session index while a segment
    // is read. Confirm the selected provenance still belongs to this session.
    let latest = current
        .store
        .get(&format!("session:{sid}"))
        .await?
        .context("Current session unavailable")?;
    if segment_entry.is_some()
        && parsed.query.is_none()
        && metadata(&latest)?
            .iter()
            .all(|entry| entry["segment_id"] != parsed.segment_id.as_deref().unwrap())
    {
        bail!("Compacted segment index changed during read");
    }
    Ok(output)
}
/// Run `recall_compacted` at `call`'s position; rejections are tool results, not errors.
pub async fn execute(
    host: &dyn NativeHost,
    call: Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    if !owns(name) {
        bail!("Unknown compacted recall tool");
    }
    if cancel.is_cancelled() {
        bail!("tool execution cancelled");
    }
    let result = tokio::select! {
        _ = cancel.cancelled() => bail!("tool execution cancelled"),
        result = work(host, call.sid, call.run_id, args) => result,
    };
    if cancel.is_cancelled() {
        bail!("tool execution cancelled");
    }
    Ok(match result {
        Ok(output) => json!({"status":"success","output":output}),
        Err(error) => json!({"status":"error","error_kind":"compacted_recall_rejected",
            "output":error.to_string()}),
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_selector_names_the_broken_rule() {
        let base = || Args {
            segment_id: None,
            offset_items: 0,
            limit_items: 1,
            tool_call_id: None,
            offset_chars: 0,
            limit_chars: 4096,
            query: None,
        };
        let refusal = |args: Args| validate(&args).unwrap_err().to_string();
        assert!(validate(&base()).is_ok());
        let query = refusal(Args {
            query: Some("word".into()),
            offset_items: 2,
            ..base()
        });
        assert!(query.starts_with("Invalid compacted segment selector: query takes no"));
        assert!(refusal(Args {
            offset_chars: 10,
            ..base()
        })
        .contains("offset_chars needs a segment_id or tool_call_id"));
        assert!(refusal(Args {
            segment_id: Some("segment-1".into()),
            offset_chars: 10,
            limit_items: 2,
            ..base()
        })
        .contains("needs limit_items 1"));
        assert!(refusal(Args {
            limit_items: 21,
            ..base()
        })
        .contains("limit_items must be 1-20"));
    }
    #[test]
    fn list_and_page_are_bounded_and_preserve_provenance() {
        let source = vec![
            json!({"type":"message","role":"user","content":"before"}),
            json!({"type":"reasoning","encrypted_content":"SECRET"}),
            json!({"type":"message","role":"assistant","content":"after"}),
        ];
        let digest = digest(&source);
        let entry = json!({"segment_id":"segment-1","source_digest":digest,
            "item_count":3,"created_at":1});
        let record = json!({"schema_version":1,"session_id":"owned","segment_id":"segment-1",
            "source_digest":digest,"source":source});
        let args = Args {
            segment_id: Some("segment-1".into()),
            offset_items: 0,
            limit_items: 3,
            tool_call_id: None,
            offset_chars: 0,
            limit_chars: 4096,
            query: None,
        };
        let page = segment_page(&record, &entry, "owned", &args).unwrap();
        assert_eq!(page["items"].as_array().unwrap().len(), 2);
        assert!(!page.to_string().contains("SECRET"));
        assert_eq!(page["total_items"], 3);
        assert!(segment_page(&record, &entry, "foreign", &args).is_err());
        assert!(segment_page(
            &record,
            &entry,
            "owned",
            &Args {
                offset_items: 4,
                ..args
            }
        )
        .is_err());
    }
    #[test]
    fn guidance_and_selectors_do_not_expand_recall_authority() {
        let mut source = vec![
            json!({"type":"function_call","name":"read_own_prompt","call_id":"one"}),
            json!({"type":"function_call_output","call_id":"one","output":"PROMPT SECRET"}),
            json!({"type":"message","role":"assistant","deepseek_reasoning":"THOUGHT","content":"visible"}),
        ];
        mask_guidance(&mut source);
        assert!(!json!(source).to_string().contains("PROMPT SECRET"));
        assert!(!json!(source).to_string().contains("THOUGHT"));
        assert!(serde_json::from_value::<Args>(json!({"session_id":"foreign"})).is_err());
        assert!(validate(&Args {
            segment_id: Some("../foreign".into()),
            offset_items: 0,
            limit_items: 1,
            tool_call_id: None,
            offset_chars: 0,
            limit_chars: 4096,
            query: None,
        })
        .is_err());
    }
    fn args(value: Value) -> Args {
        serde_json::from_value(value).unwrap()
    }
    #[test]
    fn query_is_exclusive_and_bounded() {
        assert!(validate(&args(json!({"query":"build cache"}))).is_ok());
        assert!(validate(&args(json!({"query":"x","segment_id":"segment-1"}))).is_ok());
        assert!(validate(&args(json!({"query":"x","tool_call_id":"call-1"}))).is_err());
        assert!(validate(&args(json!({"query":"x","offset_items":2}))).is_err());
        assert!(validate(&args(json!({"query":"   "}))).is_err());
        assert!(validate(&args(json!({"query":"a".repeat(501)}))).is_err());
        assert!(validate(&args(json!({"offset_items":32}))).is_ok());
        assert!(validate(&args(json!({"tool_call_id":"c","offset_items":1}))).is_err());
    }
    #[test]
    fn listing_has_no_cap_and_pages_newest_first() {
        let entries = (0..70)
            .map(|i| json!({"segment_id":format!("s{i}")}))
            .collect::<Vec<_>>();
        let first = list_page(&entries, 0, None);
        assert_eq!(first["count"], 32);
        assert_eq!(first["total_segments"], 70);
        assert_eq!(first["segments"][0]["segment_id"], "s69");
        assert_eq!(first["has_more"], true);
        let last = list_page(&entries, 64, None);
        assert_eq!(last["count"], 6);
        assert_eq!(last["segments"][5]["segment_id"], "s0");
        assert_eq!(last["has_more"], false);
    }
    fn verified(id: &str, source: Vec<Value>) -> (String, Vec<Value>) {
        let digest = digest(&source);
        let entry = json!({"segment_id":id,"source_digest":digest,
            "item_count":source.len(),"created_at":1});
        let record = json!({"schema_version":2,"session_id":"owned","segment_id":id,
            "source_digest":digest,"source":source});
        (
            id.into(),
            verified_source(&record, &entry, "owned", id).unwrap(),
        )
    }
    #[test]
    fn query_searches_across_segments_ranked_newest_first() {
        // Newest segment first, as `work` orders them.
        let segments = vec![
            verified(
                "new",
                vec![
                    json!({"type":"message","role":"user","content":"The Cache was cold"}),
                    json!({"type":"reasoning","encrypted_content":"cache SECRET"}),
                ],
            ),
            verified(
                "old",
                vec![
                    json!({"type":"message","role":"assistant","content":"nothing here"}),
                    json!({"type":"function_call_output","call_id":"c",
                        "name":"file_read","output":"build cache warmed"}),
                ],
            ),
        ];
        let words = query_words("BUILD cache");
        let result = search(&segments, &words, 10).unwrap();
        assert_eq!(result["count"], 2);
        // Both words beat one word, regardless of segment age.
        assert_eq!(result["matches"][0]["segment_id"], "old");
        assert_eq!(result["matches"][0]["item_index"], 1);
        assert_eq!(result["matches"][0]["words_matched"], 2);
        assert_eq!(result["matches"][1]["segment_id"], "new");
        assert!(!result.to_string().contains("SECRET"));
        // Within one segment only.
        let one = search(&segments[..1], &words, 10).unwrap();
        assert_eq!(one["count"], 1);
        assert_eq!(one["matches"][0]["segment_id"], "new");
        assert_eq!(search(&segments, &words, 1).unwrap()["count"], 1);
        let long = "x".repeat(2000) + "needle" + &"y".repeat(2000);
        let big = verified("big", vec![json!({"type":"message","content":long})]);
        let hit = search(&[big], &query_words("needle"), 5).unwrap();
        let excerpt = hit["matches"][0]["excerpt"].as_str().unwrap();
        assert!(excerpt.contains("needle") && excerpt.chars().count() <= EXCERPT_CHARS);
    }
}
