//! Usage report computation over samples the host has already authorized. It
//! reads nothing itself; the host collects runs, resets and labels.
//! An edit here ships as a module release of the usage-reports service alone.
use serde_json::{json, Value};
use std::collections::HashMap;
use webagent_usage::{Sample, TotalsItem, UsageReports};

pub struct Reports;

impl UsageReports for Reports {
    async fn analytics(
        &self,
        samples: &[Sample],
        interval: &str,
        group_by: &str,
        labels: &HashMap<String, String>,
        now: i64,
    ) -> anyhow::Result<Option<Value>> {
        Ok(analytics(samples, interval, group_by, labels, now))
    }
    async fn model_totals(
        &self,
        samples: &[Sample],
        entry: &str,
        model: &str,
        include_unassigned: bool,
    ) -> anyhow::Result<Value> {
        Ok(model_totals(samples, entry, model, include_unassigned))
    }
    async fn totals_after_resets(
        &self,
        samples: &[Sample],
        resets: &HashMap<String, Value>,
        items: &[TotalsItem],
    ) -> anyhow::Result<Vec<Value>> {
        let kept = after_resets(samples, resets);
        Ok(items
            .iter()
            .map(|item| model_totals(&kept, &item.entry_id, &item.model, item.include_unassigned))
            .collect())
    }
    async fn analytics_after_resets(
        &self,
        samples: &[Sample],
        resets: &HashMap<String, Value>,
        interval: &str,
        group_by: &str,
        labels: &HashMap<String, String>,
        now: i64,
    ) -> anyhow::Result<Option<Value>> {
        Ok(analytics(
            &after_resets(samples, resets),
            interval,
            group_by,
            labels,
            now,
        ))
    }
    async fn apply_resets(
        &self,
        samples: &[Sample],
        resets: &Value,
    ) -> anyhow::Result<Vec<Sample>> {
        Ok(samples
            .iter()
            .cloned()
            .filter_map(|mut sample| apply_resets(&mut sample, resets).then_some(sample))
            .collect())
    }
    async fn mark_reset(
        &self,
        resets: &Value,
        kind: &str,
        model: &str,
        now: i64,
    ) -> anyhow::Result<Option<Value>> {
        let mut resets = resets.clone();
        let changed = if kind == "undo" {
            undo_reset(&mut resets)
        } else {
            mark_reset(&mut resets, kind, model, now)
        };
        Ok(changed.then_some(resets))
    }
}

// Civil UTC date from Unix seconds (Howard Hinnant's days-to-civil).
fn stamp(at: i64, minutes: bool) -> String {
    let (days, secs) = (at.div_euclid(86400), at.rem_euclid(86400));
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    if minutes {
        format!(
            "{y:04}-{m:02}-{d:02}T{:02}:{:02}",
            secs / 3600,
            secs % 3600 / 60
        )
    } else {
        format!("{y:04}-{m:02}-{d:02}")
    }
}
fn tokens(usage: &Value) -> u64 {
    usage["input_tokens"]
        .as_u64()
        .unwrap_or(0)
        .saturating_add(usage["output_tokens"].as_u64().unwrap_or(0))
}
fn cost(usage: &Value) -> f64 {
    usage["known_cost_usd"]
        .as_f64()
        .filter(|v| v.is_finite() && *v >= 0.)
        .unwrap_or(0.)
}

/// Bucketed usage series for the model analytics chart. `minute` covers the last
/// hour, `hour` the last two days, `day` every day from the first sample to now.
pub fn analytics(
    samples: &[Sample],
    interval: &str,
    group_by: &str,
    labels: &HashMap<String, String>,
    now: i64,
) -> Option<Value> {
    let (width, fixed) = match interval {
        "minute" => (60, Some(60)),
        "hour" => (3600, Some(48)),
        "day" => (86400, None),
        _ => return None,
    };
    if !matches!(group_by, "models" | "sessions" | "agents" | "agent_models") {
        return None;
    }
    let last = now.div_euclid(width);
    let first = match fixed {
        Some(n) => last - n + 1,
        None => samples
            .iter()
            .map(|s| s.at.div_euclid(width))
            .min()
            .unwrap_or(last)
            .min(last)
            .max(last - 3660),
    };
    let mut days: Vec<Value> = (first..=last)
        .map(|b| json!({"date":stamp(b*width,fixed.is_some()),"models":{}}))
        .collect();
    let (mut totals, mut meta, mut series_labels) = (
        HashMap::<String, u64>::new(),
        serde_json::Map::new(),
        serde_json::Map::new(),
    );
    for s in samples {
        let bucket = s.at.div_euclid(width);
        if bucket < first || bucket > last {
            continue;
        }
        let model = if s.model.is_empty() {
            "unknown"
        } else {
            &s.model
        };
        let key = match group_by {
            "models" => model.to_owned(),
            "sessions" => s.session.clone(),
            "agents" => s.agent.clone(),
            _ => format!("{}/{model}", s.agent),
        };
        if group_by == "agent_models" {
            meta.insert(
                key.clone(),
                json!({"agent_id":s.agent,"agent_label":labels.get(&s.agent).unwrap_or(&s.agent)}),
            );
            series_labels.insert(key.clone(), json!(model));
        } else if let Some(label) = labels.get(&key) {
            series_labels.insert(key.clone(), json!(label));
        }
        let cell = &mut days[(bucket - first) as usize]["models"][&key];
        cell["usage_tokens"] = json!(cell["usage_tokens"]
            .as_u64()
            .unwrap_or(0)
            .saturating_add(tokens(&s.usage)));
        cell["cost_usd"] = json!(cell["cost_usd"].as_f64().unwrap_or(0.) + cost(&s.usage));
        // Compaction calls count in their model's series and are marked in its details.
        if s.usage["compaction"] == true {
            cell["compaction_tokens"] = json!(cell["compaction_tokens"]
                .as_u64()
                .unwrap_or(0)
                .saturating_add(tokens(&s.usage)));
        }
        // So do the calls that reviewed incoming messages.
        if s.usage["review"] == true {
            cell["review_tokens"] = json!(cell["review_tokens"]
                .as_u64()
                .unwrap_or(0)
                .saturating_add(tokens(&s.usage)));
        }
        *totals.entry(key).or_default() += tokens(&s.usage);
    }
    let mut models: Vec<(String, u64)> = totals.into_iter().collect();
    models.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Some(
        json!({"days":days,"models":models.into_iter().map(|m|m.0).collect::<Vec<_>>(),"group_by":group_by,"interval":interval,"series_labels":series_labels,"series_meta":meta}),
    )
}

/// Lifetime totals for one model-table row. A row is matched by entry id; rows
/// recorded without one count only when `include_unassigned` and the model matches.
pub fn model_totals(
    samples: &[Sample],
    entry: &str,
    model: &str,
    include_unassigned: bool,
) -> Value {
    let (mut input, mut output, mut usd, mut compaction) = (0u64, 0u64, 0f64, 0u64);
    let mut review = 0u64;
    for s in samples.iter().filter(|s| {
        if entry.is_empty() {
            s.model == model
        } else {
            s.entry == entry || (include_unassigned && s.entry.is_empty() && s.model == model)
        }
    }) {
        input = input.saturating_add(s.usage["input_tokens"].as_u64().unwrap_or(0));
        output = output.saturating_add(s.usage["output_tokens"].as_u64().unwrap_or(0));
        usd += cost(&s.usage);
        if s.usage["compaction"] == true {
            compaction = compaction.saturating_add(tokens(&s.usage));
        }
        if s.usage["review"] == true {
            review = review.saturating_add(tokens(&s.usage));
        }
    }
    json!({"total_input_tokens":input,"total_output_tokens":output,"total_cost_usd":usd,"total_compaction_tokens":compaction,"total_review_tokens":review})
}

/// Record a reset at `now`: `model` clears that model's history; `all`, `input`,
/// `output` or `cost` zero those counters for earlier runs. Run records stay intact.
/// The markers before the latest reset are kept so it can be undone once.
pub fn mark_reset(resets: &mut Value, kind: &str, model: &str, now: i64) -> bool {
    let fields: &[&str] = match kind {
        "model" if !model.is_empty() => &[],
        "all" => &["input", "output", "cost"],
        "input" => &["input"],
        "output" => &["output"],
        "cost" => &["cost"],
        _ => return false,
    };
    let previous = json!({"models":resets["models"].clone(),"fields":resets["fields"].clone()});
    if kind == "model" {
        resets["models"][model] = json!(now);
    }
    for field in fields {
        resets["fields"][*field] = json!(now);
    }
    resets["undo"] = previous;
    true
}
/// Restore the markers from before the latest reset; false when there is nothing to undo.
pub fn undo_reset(resets: &mut Value) -> bool {
    let Some(previous) = resets
        .as_object_mut()
        .and_then(|r| r.remove("undo"))
        .filter(Value::is_object)
    else {
        return false;
    };
    resets["models"] = previous["models"].clone();
    resets["fields"] = previous["fields"].clone();
    true
}
/// The samples left after each one's agent's markers (`resets` keyed by agent).
fn after_resets(samples: &[Sample], resets: &HashMap<String, Value>) -> Vec<Sample> {
    samples
        .iter()
        .filter_map(|sample| {
            let mut sample = sample.clone();
            let markers = resets.get(&sample.agent).unwrap_or(&Value::Null);
            apply_resets(&mut sample, markers).then_some(sample)
        })
        .collect()
}

/// Apply recorded resets to one sample; false when its model's history was cleared.
pub fn apply_resets(sample: &mut Sample, resets: &Value) -> bool {
    if resets["models"][sample.model.as_str()]
        .as_i64()
        .is_some_and(|at| sample.at <= at)
    {
        return false;
    }
    for (field, key, zero) in [
        ("input", "input_tokens", json!(0)),
        ("output", "output_tokens", json!(0)),
        ("cost", "known_cost_usd", json!(0.0)),
    ] {
        if resets["fields"][field]
            .as_i64()
            .is_some_and(|at| sample.at <= at)
        {
            sample.usage[key] = zero;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample(
        at: i64,
        agent: &str,
        entry: &str,
        model: &str,
        input: u64,
        output: u64,
        usd: f64,
    ) -> Sample {
        Sample {
            at,
            session: "s1".into(),
            agent: agent.into(),
            entry: entry.into(),
            model: model.into(),
            usage: json!({"input_tokens":input,"output_tokens":output,"known_cost_usd":usd}),
        }
    }
    #[test]
    fn message_reviews_count_in_their_model_and_are_marked() {
        let mut reviewed = sample(60, "a", "e1", "m1", 100, 5, 0.1);
        reviewed.session = String::new();
        reviewed.usage["review"] = json!(true);
        let samples = [sample(60, "a", "e1", "m1", 10, 1, 0.2), reviewed];
        let totals = model_totals(&samples, "e1", "m1", false);
        assert_eq!(totals["total_input_tokens"], 110);
        assert_eq!(totals["total_review_tokens"], 105);
        let chart = analytics(&samples, "minute", "models", &HashMap::new(), 100).unwrap();
        let cell = &chart["days"].as_array().unwrap().last().unwrap()["models"]["m1"];
        assert_eq!(
            (&cell["usage_tokens"], &cell["review_tokens"]),
            (&json!(116), &json!(105))
        );
    }
    #[test]
    fn analytics_buckets_and_totals_match_samples() {
        let day = 86400;
        let now = 20_000 * day + 3600;
        let samples = [
            sample(now - 2 * day, "a", "e1", "m1", 10, 5, 0.5),
            sample(now, "a", "e1", "m1", 3, 1, 0.),
            sample(now, "b", "", "m2", 7, 0, 0.25),
            sample(now - 40 * day, "a", "e1", "m1", 1, 1, 0.),
        ];
        let labels = HashMap::from([("b".to_string(), "Agent B".to_string())]);
        let out = analytics(&samples, "day", "models", &labels, now).unwrap();
        let days = out["days"].as_array().unwrap();
        assert_eq!(days.len(), 41);
        assert_eq!(days[40]["date"], stamp(now, false));
        assert_eq!(days[40]["models"]["m1"]["usage_tokens"], 4);
        assert_eq!(days[38]["models"]["m1"]["cost_usd"], 0.5);
        assert_eq!(out["models"], json!(["m1", "m2"]));
        let agents = analytics(&samples, "day", "agents", &labels, now).unwrap();
        assert_eq!(agents["series_labels"]["b"], "Agent B");
        let nested = analytics(&samples, "day", "agent_models", &labels, now).unwrap();
        assert_eq!(nested["series_meta"]["b/m2"]["agent_label"], "Agent B");
        assert_eq!(nested["series_labels"]["b/m2"], "m2");
        let hours = analytics(&samples, "hour", "sessions", &labels, now).unwrap();
        assert_eq!(hours["days"].as_array().unwrap().len(), 48);
        assert_eq!(hours["models"], json!(["s1"]));
        assert!(analytics(&samples, "week", "models", &labels, now).is_none());
        assert_eq!(stamp(0, true), "1970-01-01T00:00");
        assert_eq!(stamp(951_782_400, false), "2000-02-29");
        assert_eq!(
            model_totals(&samples, "e1", "m1", false),
            json!({"total_input_tokens":14,"total_output_tokens":7,"total_cost_usd":0.5,"total_compaction_tokens":0,"total_review_tokens":0})
        );
        // A compaction share counts in its model's series and totals, marked in the details.
        let mut folded = sample(now, "a", "e1", "m1", 20, 2, 0.);
        folded.usage["compaction"] = json!(true);
        let marked = analytics(
            &[samples[1].clone(), folded.clone()],
            "day",
            "models",
            &labels,
            now,
        )
        .unwrap();
        assert_eq!(marked["days"][0]["models"]["m1"]["usage_tokens"], 26);
        assert_eq!(marked["days"][0]["models"]["m1"]["compaction_tokens"], 22);
        assert_eq!(
            model_totals(&[folded], "e1", "m1", false)["total_compaction_tokens"],
            22
        );
        assert_eq!(
            model_totals(&samples, "e2", "m2", true)["total_input_tokens"],
            7
        );
        assert_eq!(
            model_totals(&samples, "e2", "m2", false)["total_input_tokens"],
            0
        );
    }
    #[test]
    fn resets_clear_models_and_zero_counters_before_their_time() {
        let mut resets = Value::Null;
        assert!(
            mark_reset(&mut resets, "model", "m1", 100)
                && mark_reset(&mut resets, "output", "", 200)
                && !mark_reset(&mut resets, "model", "", 1)
                && !mark_reset(&mut resets, "week", "", 1)
        );
        let mut old = sample(100, "a", "e1", "m1", 5, 5, 1.);
        let mut kept = sample(101, "a", "e1", "m1", 5, 5, 1.);
        let mut other = sample(150, "a", "", "m2", 3, 4, 0.5);
        assert!(!apply_resets(&mut old, &resets));
        assert!(apply_resets(&mut kept, &resets) && apply_resets(&mut other, &resets));
        assert_eq!(
            (
                kept.usage["input_tokens"].as_u64(),
                kept.usage["output_tokens"].as_u64(),
                kept.usage["known_cost_usd"].as_f64()
            ),
            (Some(5), Some(0), Some(1.))
        );
        assert!(mark_reset(&mut resets, "all", "", 300));
        let mut late = sample(250, "a", "", "m2", 3, 4, 0.5);
        apply_resets(&mut late, &resets);
        assert_eq!(
            model_totals(&[late], "", "m2", false),
            json!({"total_input_tokens":0,"total_output_tokens":0,"total_cost_usd":0.0,"total_compaction_tokens":0,"total_review_tokens":0})
        );
        // Undo restores the markers from before the latest reset, once.
        assert!(undo_reset(&mut resets));
        assert_eq!(resets["fields"]["input"], Value::Null);
        assert_eq!(resets["fields"]["output"], 200);
        let mut late = sample(250, "a", "", "m2", 3, 4, 0.5);
        apply_resets(&mut late, &resets);
        assert_eq!(late.usage["input_tokens"], 3);
        assert!(!undo_reset(&mut resets));
        let mut cleared = Value::Null;
        assert!(mark_reset(&mut cleared, "model", "m1", 100) && undo_reset(&mut cleared));
        assert!(apply_resets(
            &mut sample(50, "a", "e1", "m1", 1, 1, 0.),
            &cleared
        ));
    }
    #[tokio::test]
    async fn interface_matches_the_functions() {
        let samples = vec![
            sample(100, "a", "e1", "m1", 5, 5, 1.),
            sample(200, "a", "", "m2", 3, 4, 0.5),
        ];
        let resets = Reports
            .mark_reset(&Value::Null, "model", "m1", 150)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            Reports.apply_resets(&samples, &resets).await.unwrap(),
            vec![samples[1].clone()]
        );
        assert!(Reports
            .mark_reset(&resets, "week", "", 1)
            .await
            .unwrap()
            .is_none());
        assert!(Reports
            .mark_reset(&Value::Null, "undo", "", 1)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            Reports
                .model_totals(&samples, "e1", "m1", false)
                .await
                .unwrap(),
            model_totals(&samples, "e1", "m1", false)
        );
        let labels = HashMap::new();
        assert_eq!(
            Reports
                .analytics(&samples, "day", "models", &labels, 300)
                .await
                .unwrap(),
            analytics(&samples, "day", "models", &labels, 300)
        );
    }

    /// The one-call path (trimmed samples, resets keyed by agent, all rows at once) gives
    /// the same totals and chart as the old path (full samples, per-agent apply_resets,
    /// one model_totals per row), with resets, unassigned entries, compaction shares,
    /// several agents and the administrator view (one global marker set under agent "").
    #[tokio::test]
    async fn usage_report_one_call_matches_old_path() {
        let full = |mut s: Sample| {
            for (k, v) in [
                ("cached_input_tokens", json!(5)),
                ("cache_write_tokens", json!(2)),
                ("latest", json!({"input_tokens": 1})),
                ("cache_estimate", json!({"x": 1})),
            ] {
                s.usage[k] = v;
            }
            s
        };
        let mut compacted = sample(200, "a", "e1", "m1", 40, 4, 0.25);
        compacted.usage["compaction"] = json!(true);
        let samples: Vec<Sample> = [
            sample(100, "a", "e1", "m1", 10, 5, 0.5),
            sample(300, "a", "e1", "m1", 3, 1, 0.1),
            compacted,
            sample(300, "a", "", "m1", 7, 2, 0.2),
            sample(300, "b", "e1", "m1", 11, 6, 0.3),
            sample(120, "b", "e2", "m2", 9, 9, 1.0),
            sample(50, "a", "e3", "gone", 1, 1, 1.0),
            sample(50, "b", "e3", "gone", 2, 2, 2.0),
        ]
        .into_iter()
        .map(full)
        .collect();
        let (mut a, mut b) = (json!({}), json!({}));
        assert!(mark_reset(&mut a, "model", "gone", 60));
        assert!(mark_reset(&mut a, "output", "", 150));
        assert!(mark_reset(&mut b, "cost", "", 130));
        let items: Vec<TotalsItem> = [
            ("e1", "m1", true),
            ("e1", "m1", false),
            ("", "m1", false),
            ("e2", "m2", true),
            ("e3", "gone", true),
            ("missing", "none", true),
        ]
        .into_iter()
        .map(|(entry, model, unassigned)| TotalsItem {
            entry_id: entry.into(),
            model: model.into(),
            include_unassigned: unassigned,
        })
        .collect();
        let labels = HashMap::new();
        let trimmed: Vec<Sample> = samples
            .iter()
            .cloned()
            .map(|s| Sample {
                usage: webagent_usage::report_fields(&s.usage),
                ..s
            })
            .collect();
        // Each user's own view: markers per agent.
        let mut old = Vec::new();
        for (agent, markers) in [("a", &a), ("b", &b)] {
            let group: Vec<Sample> = samples
                .iter()
                .filter(|s| s.agent == agent)
                .cloned()
                .collect();
            old.extend(Reports.apply_resets(&group, markers).await.unwrap());
        }
        let per_agent = HashMap::from([("a".to_string(), a.clone()), ("b".to_string(), b.clone())]);
        let new = Reports
            .totals_after_resets(&trimmed, &per_agent, &items)
            .await
            .unwrap();
        for (item, got) in items.iter().zip(&new) {
            let want = Reports
                .model_totals(&old, &item.entry_id, &item.model, item.include_unassigned)
                .await
                .unwrap();
            assert_eq!(got, &want);
        }
        assert_eq!(new[0]["total_input_tokens"], 71);
        assert_eq!(new[0]["total_compaction_tokens"], 44);
        let chart = |samples: &[Sample]| analytics(samples, "day", "models", &labels, 400);
        assert_eq!(
            Reports
                .analytics_after_resets(&trimmed, &per_agent, "day", "models", &labels, 400)
                .await
                .unwrap(),
            chart(&old)
        );
        // The administrator view: agents blanked, one global marker set under "".
        let blank = |s: &Sample| Sample {
            agent: String::new(),
            session: String::new(),
            ..s.clone()
        };
        let everyone: Vec<Sample> = samples.iter().map(blank).collect();
        let everyone_trimmed: Vec<Sample> = trimmed.iter().map(blank).collect();
        let old = Reports.apply_resets(&everyone, &a).await.unwrap();
        let global = HashMap::from([(String::new(), a.clone())]);
        let new = Reports
            .totals_after_resets(&everyone_trimmed, &global, &items)
            .await
            .unwrap();
        for (item, got) in items.iter().zip(&new) {
            let want = Reports
                .model_totals(&old, &item.entry_id, &item.model, item.include_unassigned)
                .await
                .unwrap();
            assert_eq!(got, &want);
        }
        assert_eq!(
            Reports
                .analytics_after_resets(&everyone_trimmed, &global, "day", "models", &labels, 400)
                .await
                .unwrap(),
            chart(&old)
        );
    }
}
