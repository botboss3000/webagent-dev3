//! Provider usage normalization, per-run accumulation, bounded public projection
//! and session totals. Provider-reported accounting is separate from the
//! byte-measured model envelope; the host owns record keys, sealing and caching.
//! Report computation lives in `webagent-usage-reports` behind `UsageReports`.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};
use std::collections::HashMap;
use std::future::Future;
use webagent_module_service::module_interface;

pub mod catalog_calls;

const COUNTERS: [&str; 8] = [
    "input_tokens",
    "output_tokens",
    "cached_input_tokens",
    "cache_write_tokens",
    "reported_calls",
    "unreported_calls",
    "unknown_cost_calls",
    "unknown_cache_calls",
];

/// A provider account's limit state as a bridge reports it, bounded and with known fields only:
/// `{provider, status: "ok"|"over", windows: [{name, used_percent, resets_at}], detail, updated}`.
/// Null when the value is not such an object.
pub fn limits(value: &Value) -> Value {
    let Some(object) = value.as_object() else {
        return Value::Null;
    };
    let text = |v: &Value, max: usize| -> Value {
        v.as_str()
            .map(|t| {
                t.chars()
                    .filter(|c| !c.is_control())
                    .take(max)
                    .collect::<String>()
            })
            .map_or(Value::Null, Value::from)
    };
    let windows: Vec<Value> = object
        .get("windows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|w| {
            let used = w["used_percent"]
                .as_f64()
                .filter(|v| v.is_finite() && (0. ..=1000.).contains(v))?;
            Some(
                json!({"name":text(&w["name"], 40),"used_percent":(used * 10.).round() / 10.,
                "resets_at":w["resets_at"].as_u64()}),
            )
        })
        .take(8)
        .collect();
    let status = match object.get("status").and_then(Value::as_str) {
        Some("over") => "over",
        _ => "ok",
    };
    json!({"provider":text(&object.get("provider").cloned().unwrap_or_default(), 64),"status":status,
        "windows":windows,"detail":text(&object.get("detail").cloned().unwrap_or_default(), 260),
        "updated":object.get("updated").and_then(Value::as_u64)})
}

/// The counts a provider reported with an answer, in one form for every spelling; `None` when it
/// reported none. `input_tokens` is the whole input, with cached and cache-write tokens in it.
/// Gemini's picture answers carry `usageMetadata` instead of `usage`.
pub fn reported(response: &Value) -> Option<Value> {
    let gemini = &response["usageMetadata"];
    if gemini.is_object() && !response["usage"].is_object() {
        let count = |name: &str| gemini[name].as_u64();
        let output = count("candidatesTokenCount")
            .unwrap_or(0)
            .saturating_add(count("thoughtsTokenCount").unwrap_or(0));
        return reported(&json!({"usage":{"input_tokens":count("promptTokenCount")?,
            "output_tokens":output,"cached_input_tokens":count("cachedContentTokenCount")}}));
    }
    let usage = &response["usage"];
    let input = usage["input_tokens"]
        .as_u64()
        .or_else(|| usage["prompt_tokens"].as_u64())?;
    let output = usage["output_tokens"]
        .as_u64()
        .or_else(|| usage["completion_tokens"].as_u64())?;
    if input > 1_000_000_000 || output > 1_000_000_000 {
        return None;
    }
    let cached = usage["input_tokens_details"]["cached_tokens"]
        .as_u64()
        .or_else(|| usage["prompt_tokens_details"]["cached_tokens"].as_u64())
        .or_else(|| usage["prompt_cache_hit_tokens"].as_u64())
        .or_else(|| usage["cached_input_tokens"].as_u64())
        .filter(|v| *v <= input);
    // Tokens written into the provider's cache (bridges report them apart; Anthropic names them
    // cache_creation_input_tokens). Zero when a provider reports none.
    let written = usage["prompt_tokens_details"]["cache_write_tokens"]
        .as_u64()
        .or_else(|| usage["input_tokens_details"]["cache_write_tokens"].as_u64())
        .or_else(|| usage["cache_creation_input_tokens"].as_u64())
        .filter(|v| *v <= input)
        .unwrap_or(0);
    let cost = usage["cost"]
        .as_f64()
        .or_else(|| usage["cost_usd"].as_f64())
        .filter(|v| v.is_finite() && *v >= 0. && *v <= 1_000_000.);
    Some(
        json!({"input_tokens":input,"output_tokens":output,"cached_input_tokens":cached,"cache_write_tokens":written,"cost_usd":cost,"source":"provider","limits":limits(&usage["limits"])}),
    )
}
pub fn record(run: &mut Value, response: &Value) {
    let sample = reported(response);
    let mut usage = if run["usage"].is_object() {
        run["usage"].clone()
    } else {
        json!({"input_tokens":0,"output_tokens":0,"cached_input_tokens":0,"cache_write_tokens":0,"reported_calls":0,"unreported_calls":0,"known_cost_usd":0.0,"unknown_cost_calls":0,"unknown_cache_calls":0})
    };
    // Always there, also when no own model answers: only a run last called before own costs were
    // counted is without it, and a report judges that one by the model it ended with.
    if usage["own_cost_usd"].is_null() {
        usage["own_cost_usd"] = json!(0.0);
    }
    if let Some(sample) = &sample {
        for field in [
            "input_tokens",
            "output_tokens",
            "cached_input_tokens",
            "cache_write_tokens",
        ] {
            usage[field] = json!(usage[field]
                .as_u64()
                .unwrap_or(0)
                .saturating_add(sample[field].as_u64().unwrap_or(0)));
        }
        if sample["cached_input_tokens"].is_null() {
            usage["unknown_cache_calls"] =
                json!(usage["unknown_cache_calls"].as_u64().unwrap_or(0) + 1);
        }
        usage["reported_calls"] = json!(usage["reported_calls"].as_u64().unwrap_or(0) + 1);
        if let Some(cost) = sample["cost_usd"].as_f64() {
            usage["known_cost_usd"] = json!(usage["known_cost_usd"].as_f64().unwrap_or(0.) + cost);
        } else {
            usage["unknown_cost_calls"] =
                json!(usage["unknown_cost_calls"].as_u64().unwrap_or(0) + 1);
        }
    } else {
        usage["unknown_cache_calls"] =
            json!(usage["unknown_cache_calls"].as_u64().unwrap_or(0) + 1);
        usage["unreported_calls"] = json!(usage["unreported_calls"].as_u64().unwrap_or(0) + 1);
        usage["unknown_cost_calls"] = json!(usage["unknown_cost_calls"].as_u64().unwrap_or(0) + 1);
    }
    usage["latest"] = sample.unwrap_or(Value::Null);
    run["usage"] = usage;
}
// A fixed numeric projection cannot disclose provider extras or request context.
pub fn public(value: &Value) -> Value {
    if !value.is_object() {
        return Value::Null;
    }
    let mut result = serde_json::Map::new();
    for field in COUNTERS {
        result.insert(field.into(), json!(value[field].as_u64().unwrap_or(0)));
    }
    result.insert(
        "known_cost_usd".into(),
        json!(value["known_cost_usd"]
            .as_f64()
            .filter(|v| v.is_finite() && *v >= 0.)),
    );
    if let Some(own) = value["own_cost_usd"].as_f64() {
        result.insert("own_cost_usd".into(), json!(own));
    }
    if let Some(mut sample) = reported(&json!({"usage":value["latest"]})) {
        if value["latest"]["own"] == true {
            sample["own"] = json!(true);
        }
        result.insert("latest".into(), sample);
    }
    if let Some(estimate) = cache_estimate(&value["cache_estimate"]) {
        result.insert("cache_estimate".into(), estimate);
    }
    Value::Object(result)
}

/// Whether roster entry `entry` is known to be a model somebody connected, not one of the Model
/// catalog. A call that names no entry is not known.
#[must_use]
pub fn own_entry(entry: &str) -> bool {
    !entry.is_empty() && !entry.starts_with("platform:")
}

/// Leaves in a public `usage` only what the models people connected themselves cost
/// (`own_cost_usd`). What a catalog model costs is for administrators: beside the owners' price it
/// would tell the markup. A cost whose model is not known, as in records made before this was
/// counted, goes too; then a call of unknown cost is reported, so nobody reads the rest as the whole.
pub fn hide_catalog_cost(usage: &mut Value) {
    let Some(fields) = usage.as_object_mut() else {
        return;
    };
    let own = fields
        .remove("own_cost_usd")
        .and_then(|own| own.as_f64())
        .unwrap_or(0.);
    let known = fields.get("known_cost_usd").and_then(Value::as_f64);
    if known.is_some_and(|known| known - own > 1e-9) {
        let unknown = fields.get("unknown_cost_calls").and_then(Value::as_u64);
        fields.insert(
            "unknown_cost_calls".into(),
            json!(unknown.unwrap_or(0).max(1)),
        );
        fields.insert("known_cost_usd".into(), json!(own));
    }
    if let Some(latest) = fields.get_mut("latest").and_then(Value::as_object_mut) {
        if latest.remove("own").is_none() {
            latest.insert("cost_usd".into(), Value::Null);
        }
    }
}

/// The last call's prefix-match estimate, limited to its numbers and a fixed set of labels.
fn cache_estimate(value: &Value) -> Option<Value> {
    let first_change = value["first_change"].as_str().filter(|label| {
        [
            "no_previous_call",
            "tools",
            "instructions",
            "history",
            "appended",
        ]
        .contains(label)
    })?;
    Some(json!({"matched_bytes":value["matched_bytes"].as_u64()?,
        "sent_bytes":value["sent_bytes"].as_u64()?,"first_change":first_change,
        "first_change_entry":value["first_change_entry"].as_u64()}))
}

/// Sealed session-total records inside the caller's transaction.
pub trait SessionRecords: Sync {
    /// Public usage this run last contributed, or null before its first save.
    fn previous_run_usage(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        run: &Value,
    ) -> impl Future<Output = Result<Value>> + Send;
    fn read_total(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        session_id: &str,
    ) -> impl Future<Output = Result<Option<Value>>> + Send;
    fn write_total(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        session_id: &str,
        total: &Value,
    ) -> impl Future<Output = Result<()>> + Send;
    fn invalidate_total(&self, session_id: &str);
}

/// Replace this run's previous contribution to its session total, so re-saving
/// a run never double counts. Returns the run's public usage.
pub async fn stage_session_total<'a, 'c: 'a, R: SessionRecords>(
    records: &'a R,
    tx: &'a mut Transaction<'c, Sqlite>,
    run: &'a Value,
) -> Result<Value> {
    let previous = records.previous_run_usage(tx, run).await?;
    let new_usage = public(&run["usage"]);
    if new_usage.is_object() && previous != new_usage {
        let sid = run["session_id"].as_str().unwrap();
        let mut total = records.read_total(tx, sid).await?.unwrap_or(json!({}));
        for field in COUNTERS {
            total[field] = json!(total[field]
                .as_u64()
                .unwrap_or(0)
                .saturating_sub(previous[field].as_u64().unwrap_or(0))
                .saturating_add(new_usage[field].as_u64().unwrap_or(0)));
        }
        total["known_cost_usd"] = json!((total["known_cost_usd"].as_f64().unwrap_or(0.)
            - previous["known_cost_usd"].as_f64().unwrap_or(0.)
            + new_usage["known_cost_usd"].as_f64().unwrap_or(0.))
        .max(0.));
        if new_usage["own_cost_usd"].is_number() {
            total["own_cost_usd"] = json!((total["own_cost_usd"].as_f64().unwrap_or(0.)
                - previous["own_cost_usd"].as_f64().unwrap_or(0.)
                + new_usage["own_cost_usd"].as_f64().unwrap_or(0.))
            .max(0.));
        }
        records.write_total(tx, sid, &total).await?;
        // Aggregates are read from the database; they must not use the doc cache.
        records.invalidate_total(sid);
    }
    Ok(new_usage)
}

/// One run's public usage, attributed to its last update and its session's agent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub at: i64,
    pub session: String,
    pub agent: String,
    pub entry: String,
    pub model: String,
    pub usage: Value,
}

/// One model-table row asked for in a batched totals request.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TotalsItem {
    pub entry_id: String,
    pub model: String,
    pub include_unassigned: bool,
}

/// Most rows one batched totals request may ask for.
pub const MAX_TOTALS_ITEMS: usize = 100;

/// The only usage fields the reports read: token counts, known cost and the
/// compaction mark. Samples keep just these so a report holds a few numbers per run.
pub fn report_fields(usage: &Value) -> Value {
    let mut kept = json!({
        "input_tokens": usage["input_tokens"].as_u64().unwrap_or(0),
        "output_tokens": usage["output_tokens"].as_u64().unwrap_or(0),
        "known_cost_usd": usage["known_cost_usd"].clone(),
    });
    if usage["compaction"] == true {
        kept["compaction"] = json!(true);
    }
    kept
}

/// Each model's share of a run's usage (its view's `compaction_usage` or `status_usage`), taken
/// out of the run's own `usage` so nothing counts twice. `compaction` marks the shares.
#[must_use]
pub fn take_shares(rows: &Value, usage: &mut Value, compaction: bool) -> Vec<Value> {
    let mut shares = Vec::new();
    for row in rows.as_object().into_iter().flat_map(|rows| rows.values()) {
        let mut share = json!({"entry_id":row["entry_id"],"model":row["model"]});
        if compaction {
            share["compaction"] = json!(true);
        }
        for field in [
            "input_tokens",
            "output_tokens",
            "cached_input_tokens",
            "cache_write_tokens",
        ] {
            let tokens = row[field].as_u64().unwrap_or(0);
            share[field] = json!(tokens);
            usage[field] = json!(usage[field].as_u64().unwrap_or(0).saturating_sub(tokens));
        }
        let cost = row["known_cost_usd"].as_f64().unwrap_or(0.0);
        share["known_cost_usd"] = json!(cost);
        if let Some(total) = usage["known_cost_usd"].as_f64() {
            usage["known_cost_usd"] = json!((total - cost).max(0.0));
        }
        shares.push(share);
    }
    shares
}

/// Usage reports for the Models pages. `webagent-usage-reports` implements it:
/// linked into stable builds, its own service process (`usage-reports`) in dev builds.
#[module_interface(version = 1)]
pub trait UsageReports {
    /// Bucketed usage series for the model analytics chart, or None for an invalid interval or grouping.
    async fn analytics(
        &self,
        samples: &[Sample],
        interval: &str,
        group_by: &str,
        labels: &HashMap<String, String>,
        now: i64,
    ) -> anyhow::Result<Option<Value>>;
    /// Lifetime totals for one model-table row.
    async fn model_totals(
        &self,
        samples: &[Sample],
        entry: &str,
        model: &str,
        include_unassigned: bool,
    ) -> anyhow::Result<Value>;
    /// Totals for each row after applying each sample's agent's reset markers
    /// (`resets` keyed by `Sample::agent`; an absent agent has none), in one call.
    async fn totals_after_resets(
        &self,
        samples: &[Sample],
        resets: &HashMap<String, Value>,
        items: &[TotalsItem],
    ) -> anyhow::Result<Vec<Value>>;
    /// The analytics series after applying each sample's agent's reset markers, in one call.
    async fn analytics_after_resets(
        &self,
        samples: &[Sample],
        resets: &HashMap<String, Value>,
        interval: &str,
        group_by: &str,
        labels: &HashMap<String, String>,
        now: i64,
    ) -> anyhow::Result<Option<Value>>;
    /// The samples left after `resets`, with reset counters zeroed.
    async fn apply_resets(&self, samples: &[Sample], resets: &Value)
        -> anyhow::Result<Vec<Sample>>;
    /// The markers after recording reset `kind` (`undo` restores the previous ones),
    /// or None when the reset is invalid or there is nothing to undo.
    async fn mark_reset(
        &self,
        resets: &Value,
        kind: &str,
        model: &str,
        now: i64,
    ) -> anyhow::Result<Option<Value>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compaction_usage_moves_to_the_model_that_ran_it() {
        let mut usage = json!({"input_tokens":1000,"output_tokens":100,
            "cached_input_tokens":0,"cache_write_tokens":0,"known_cost_usd":1.0});
        let rows = json!({"flash":{"entry_id":"flash","model":"deepseek-flash","calls":1,
            "input_tokens":400,"output_tokens":40,"cached_input_tokens":0,
            "cache_write_tokens":0,"known_cost_usd":0.25}});
        let shares = take_shares(&rows, &mut usage, true);
        assert_eq!(shares.len(), 1);
        assert_eq!(shares[0]["model"], "deepseek-flash");
        assert_eq!(shares[0]["compaction"], true);
        assert_eq!(shares[0]["input_tokens"], 400);
        assert_eq!(usage["input_tokens"], 600);
        assert_eq!(usage["output_tokens"], 60);
        assert_eq!(usage["known_cost_usd"], 0.75);
        assert!(take_shares(&Value::Null, &mut usage, true).is_empty());
    }

    /// Only the cost of own models is left; nobody but an administrator learns the rest.
    #[test]
    fn the_cost_of_catalog_models_leaves_with_its_traces() {
        let mixed = json!({"usage":{"known_cost_usd":0.75,"own_cost_usd":0.25,
            "unknown_cost_calls":0,"reported_calls":2,"input_tokens":9,
            "latest":{"input_tokens":4,"output_tokens":1,"cost_usd":0.5}}});
        let mut usage = public(&mixed["usage"]);
        hide_catalog_cost(&mut usage);
        assert_eq!(usage["known_cost_usd"], 0.25);
        assert_eq!(usage["unknown_cost_calls"], 1);
        assert_eq!(usage["input_tokens"], 9);
        assert!(usage["latest"]["cost_usd"].is_null());
        assert!(!usage.to_string().contains("0.75") && !usage.to_string().contains("0.5"));

        // Own models only: nothing is lost, and nothing reads as unknown.
        let mut own = public(&json!({"known_cost_usd":0.25,"own_cost_usd":0.25,
            "latest":{"input_tokens":4,"output_tokens":1,"cost_usd":0.25,"own":true}}));
        hide_catalog_cost(&mut own);
        assert_eq!(own["known_cost_usd"], 0.25);
        assert_eq!(own["unknown_cost_calls"], 0);
        assert_eq!(own["latest"]["cost_usd"], 0.25);

        // A record from before the two were told apart.
        let mut old = public(&json!({"known_cost_usd":0.5,
            "latest":{"input_tokens":4,"output_tokens":1,"cost_usd":0.5}}));
        hide_catalog_cost(&mut old);
        assert_eq!(old["known_cost_usd"], 0.0);
        assert!(!old.to_string().contains("0.5"));
        hide_catalog_cost(&mut Value::Null);

        // Every counted call says what own models cost so far, also in a run that began before.
        for mut run in [json!({}), json!({"usage":{"known_cost_usd":0.5}})] {
            record(
                &mut run,
                &json!({"usage":{"input_tokens":4,"output_tokens":1,"cost":0.5}}),
            );
            assert_eq!(public(&run["usage"])["own_cost_usd"], 0.0);
        }
        // Own models that report no cost: the sum stays unknown, it does not become "nothing".
        let mut quiet = json!({});
        record(
            &mut quiet,
            &json!({"usage":{"input_tokens":4,"output_tokens":1}}),
        );
        record(&mut quiet, &json!({}));
        let mut quiet = public(&quiet["usage"]);
        hide_catalog_cost(&mut quiet);
        assert_eq!(quiet["unknown_cost_calls"], 2);

        assert!(own_entry("byo:one") && own_entry("fixture-model"));
        assert!(!own_entry("platform:one") && !own_entry(""));
    }

    /// Run status calls move to their model too, without the compaction mark.
    #[test]
    fn status_usage_moves_to_the_model_that_served_it() {
        let mut usage = json!({"input_tokens":1000,"output_tokens":100,"known_cost_usd":1.0});
        let rows = json!({"small":{"entry_id":"small","model":"small-model","calls":2,
            "input_tokens":70,"output_tokens":7}});
        let shares = take_shares(&rows, &mut usage, false);
        assert_eq!(shares[0]["entry_id"], "small");
        assert!(shares[0]["compaction"].is_null());
        assert_eq!(usage["input_tokens"], 930);
        assert_eq!(usage["output_tokens"], 93);
        assert_eq!(usage["known_cost_usd"], 1.0);
    }

    #[test]
    fn limits_keep_known_fields_only() {
        let raw = json!({"provider":"claude_bridge","status":"over","secret":"x","detail":"try\u{7}again",
            "windows":[{"name":"5h","used_percent":11.04,"resets_at":100,"extra":1},
                       {"name":"bad","used_percent":"11"}],"updated":5});
        assert_eq!(
            limits(&raw),
            json!({"provider":"claude_bridge","status":"over","detail":"tryagain","updated":5,
                "windows":[{"name":"5h","used_percent":11.0,"resets_at":100}]})
        );
        assert!(limits(&json!("over")).is_null());
        let usage = reported(&json!({"usage":{"prompt_tokens":10,"completion_tokens":2,
            "limits":{"status":"ok","windows":[]}}}))
        .unwrap();
        assert_eq!(usage["limits"]["status"], "ok");
        assert!(
            reported(&json!({"usage":{"prompt_tokens":10,"completion_tokens":2}})).unwrap()
                ["limits"]
                .is_null()
        );
    }
    use sqlx::sqlite::SqlitePoolOptions;
    use std::sync::atomic::{AtomicUsize, Ordering};
    /// Cache writes a bridge or Anthropic reports are counted apart from cache reads.
    #[test]
    fn cache_writes_are_counted_apart() {
        let mut run = json!({});
        record(
            &mut run,
            &json!({"usage":{"prompt_tokens":100,"completion_tokens":5,
            "prompt_tokens_details":{"cached_tokens":60,"cache_write_tokens":30}}}),
        );
        record(
            &mut run,
            &json!({"usage":{"input_tokens":50,"output_tokens":1,"cache_creation_input_tokens":20}}),
        );
        let out = public(&run["usage"]);
        assert_eq!(out["cache_write_tokens"], 50);
        assert_eq!(out["cached_input_tokens"], 60);
    }
    #[test]
    fn usage_is_reported_bounded_and_private() {
        let mut run = json!({});
        record(
            &mut run,
            &json!({"usage":{"prompt_tokens":20,"completion_tokens":5,"prompt_cache_hit_tokens":4,"cost":0.12,"private":"secret"}}),
        );
        record(
            &mut run,
            &json!({"usage":{"input_tokens":10,"output_tokens":2}}),
        );
        record(&mut run, &json!({}));
        let out = public(&run["usage"]);
        assert_eq!(out["input_tokens"], 30);
        assert_eq!(out["output_tokens"], 7);
        assert_eq!(out["cached_input_tokens"], 4);
        assert_eq!(out["reported_calls"], 2);
        assert_eq!(out["cache_write_tokens"], 0);
        assert_eq!(out["unreported_calls"], 1);
        assert_eq!(out["unknown_cost_calls"], 2);
        assert!(!out.to_string().contains("secret"));
        assert!(reported(&json!({"usage":{"input_tokens":-1,"output_tokens":4}})).is_none());
    }
    /// The prefix-match estimate passes through as numbers and a known label only.
    #[test]
    fn cache_estimate_is_projected_with_known_labels() {
        let run = json!({"usage":{"cache_estimate":{"matched_bytes":90,"sent_bytes":100,
            "first_change":"history","first_change_entry":3,"extra":"secret"}}});
        let out = public(&run["usage"]);
        assert_eq!(out["cache_estimate"]["matched_bytes"], 90);
        assert_eq!(out["cache_estimate"]["first_change_entry"], 3);
        assert!(!out.to_string().contains("secret"));
        let unknown =
            json!({"cache_estimate":{"matched_bytes":1,"sent_bytes":2,"first_change":"<b>"}});
        assert!(public(&unknown)["cache_estimate"].is_null());
    }
    struct Docs {
        invalidated: AtomicUsize,
    }
    async fn doc(tx: &mut Transaction<'_, Sqlite>, key: &str) -> Result<Option<Value>> {
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_optional(&mut **tx)
            .await?;
        Ok(raw.map(|raw| serde_json::from_slice(&raw)).transpose()?)
    }
    async fn put(tx: &mut Transaction<'_, Sqlite>, key: &str, value: &Value) -> Result<()> {
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value").bind(key).bind(serde_json::to_vec(value)?).execute(&mut **tx).await?;
        Ok(())
    }
    impl SessionRecords for Docs {
        async fn previous_run_usage(
            &self,
            tx: &mut Transaction<'_, Sqlite>,
            run: &Value,
        ) -> Result<Value> {
            Ok(
                doc(tx, &format!("run_view:{}", run["id"].as_str().unwrap()))
                    .await?
                    .map_or(Value::Null, |view| view["usage"].clone()),
            )
        }
        async fn read_total(
            &self,
            tx: &mut Transaction<'_, Sqlite>,
            sid: &str,
        ) -> Result<Option<Value>> {
            doc(tx, &format!("session_usage:{sid}")).await
        }
        async fn write_total(
            &self,
            tx: &mut Transaction<'_, Sqlite>,
            sid: &str,
            total: &Value,
        ) -> Result<()> {
            put(tx, &format!("session_usage:{sid}"), total).await
        }
        fn invalidate_total(&self, _: &str) {
            self.invalidated.fetch_add(1, Ordering::SeqCst);
        }
    }
    /// Stage like the run repository: total and run view commit in one transaction.
    async fn save(pool: &sqlx::SqlitePool, docs: &Docs, run: &Value, commit: bool) -> Value {
        let mut tx = pool.begin().await.unwrap();
        let usage = stage_session_total(docs, &mut tx, run).await.unwrap();
        put(
            &mut tx,
            &format!("run_view:{}", run["id"].as_str().unwrap()),
            &json!({"usage":usage}),
        )
        .await
        .unwrap();
        if commit {
            tx.commit().await.unwrap();
        } else {
            tx.rollback().await.unwrap();
        }
        usage
    }
    async fn total(pool: &sqlx::SqlitePool) -> Option<Value> {
        doc(&mut pool.begin().await.unwrap(), "session_usage:s")
            .await
            .unwrap()
    }
    #[tokio::test]
    async fn session_total_replaces_each_runs_contribution() {
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::query("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL)")
            .execute(&pool)
            .await
            .unwrap();
        let docs = Docs {
            invalidated: AtomicUsize::new(0),
        };
        let mut one = json!({"id":"r1","session_id":"s"});
        record(
            &mut one,
            &json!({"usage":{"input_tokens":20,"output_tokens":5,"cost":0.5,"private":"secret"}}),
        );
        save(&pool, &docs, &one, true).await;
        save(&pool, &docs, &one, true).await;
        assert_eq!(
            docs.invalidated.load(Ordering::SeqCst),
            1,
            "an unchanged re-save must not touch the total"
        );
        let mut two = json!({"id":"r2","session_id":"s"});
        record(
            &mut two,
            &json!({"usage":{"input_tokens":7,"output_tokens":1}}),
        );
        save(&pool, &docs, &two, true).await;
        record(
            &mut one,
            &json!({"usage":{"input_tokens":3,"output_tokens":2}}),
        );
        save(&pool, &docs, &one, true).await;
        let t = total(&pool).await.unwrap();
        assert_eq!(
            (
                t["input_tokens"].as_u64(),
                t["output_tokens"].as_u64(),
                t["reported_calls"].as_u64()
            ),
            (Some(30), Some(8), Some(3))
        );
        assert_eq!(t["known_cost_usd"], 0.5);
        assert_eq!(t["own_cost_usd"], 0.0);
        assert!(!t.to_string().contains("secret"));
        // What own models cost is a total of its own, and a second save adds nothing.
        let mut own = json!({"id":"r4","session_id":"s","usage":{"known_cost_usd":0.25,
            "own_cost_usd":0.25,"reported_calls":1}});
        save(&pool, &docs, &own, true).await;
        own["usage"]["reported_calls"] = json!(2);
        save(&pool, &docs, &own, true).await;
        let t = total(&pool).await.unwrap();
        assert_eq!(
            (&t["known_cost_usd"], &t["own_cost_usd"]),
            (&json!(0.75), &json!(0.25))
        );
        // A rolled-back save leaves the committed total untouched.
        record(
            &mut two,
            &json!({"usage":{"input_tokens":100,"output_tokens":100}}),
        );
        save(&pool, &docs, &two, false).await;
        assert_eq!(total(&pool).await.unwrap()["input_tokens"], 30);
        assert!(stage_session_total(
            &docs,
            &mut pool.begin().await.unwrap(),
            &json!({"id":"r3","session_id":"s"})
        )
        .await
        .unwrap()
        .is_null());
    }
}
