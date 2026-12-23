//! Keeps one account's package record (`module_state:<package>`) bounded. The host calls
//! [`trim`] on every write that happens anyway, before its size check, so an account that is
//! over a limit because of receipts or finished runs recovers with its next change.
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Newest request receipts kept. A receipt only answers a repeat of the same request.
pub const RECEIPTS: usize = 256;
/// Newest finished automation runs kept with their event data.
pub const FINISHED: usize = 300;
/// Newest finished runs every automation keeps, however busy the others are, while the record
/// has room.
pub const FINISHED_EACH: usize = 20;
/// Record size above which finished runs give up their event data, then their
/// [`FINISHED_EACH`] share.
const ROOMY_BYTES: usize = 2 * 1024 * 1024;
const DAY_MS: i64 = 86_400_000;

/// Drops request receipts beyond the newest [`RECEIPTS`]. In the automation record it also
/// drops the prompt and memory copies inside receipts, finished runs of deleted automations,
/// and finished runs beyond the newest [`FINISHED`] and, while the record has room, each
/// automation's newest [`FINISHED_EACH`]. Finished runs scheduled today (UTC) stay without
/// event data, because the daily cap counts them. A run that is unfinished, or that the host
/// still tracks in `admission_results` or `pending`, is never touched.
pub fn trim(package: &str, envelope: &mut Value, now_ms: i64) {
    let automation = package == "automation";
    if let Some(receipts) = envelope["receipts"].as_object_mut() {
        trim_receipts(receipts, automation);
    }
    if !automation {
        return;
    }
    let tracked = tracked(envelope);
    trim_finished(envelope, &tracked, now_ms, FINISHED_EACH);
    if size(envelope) > ROOMY_BYTES {
        for (id, run) in runs(envelope) {
            if finished(run) && !tracked.contains(id) {
                drop_event(run);
            }
        }
        if size(envelope) > ROOMY_BYTES {
            trim_finished(envelope, &tracked, now_ms, 0);
        }
    }
}

fn size(envelope: &Value) -> usize {
    serde_json::to_vec(envelope).map_or(0, |bytes| bytes.len())
}

fn trim_receipts(receipts: &mut Map<String, Value>, automation: bool) {
    if automation {
        for receipt in receipts.values_mut() {
            if let Some(result) = receipt["result"]["result"].as_object_mut() {
                result.remove("prompt");
                result.remove("memory");
            }
        }
    }
    let excess = receipts.len().saturating_sub(RECEIPTS);
    if excess == 0 {
        return;
    }
    let mut oldest: Vec<(u64, String)> = receipts
        .iter()
        .map(|(id, receipt)| {
            (
                receipt["result"]["revision"].as_u64().unwrap_or(0),
                id.clone(),
            )
        })
        .collect();
    oldest.sort_unstable();
    for (_, id) in oldest.into_iter().take(excess) {
        receipts.remove(&id);
    }
}

/// Runs whose admission or completion the host still has to deliver to the package.
fn tracked(envelope: &Value) -> BTreeSet<String> {
    let admitted = envelope["admission_results"]
        .as_object()
        .into_iter()
        .flatten();
    let pending = envelope["pending"].as_array().into_iter().flatten();
    admitted
        .map(|(id, _)| id.clone())
        .chain(pending.filter_map(|item| item["occurrence_id"].as_str().map(str::to_owned)))
        .collect()
}

fn trim_finished(envelope: &mut Value, tracked: &BTreeSet<String>, now_ms: i64, each: usize) {
    let definitions: BTreeSet<String> = envelope["state"]["definitions"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(id, _)| id.clone())
        .collect();
    let Some(runs) = envelope["state"]["occurrences"].as_object_mut() else {
        return;
    };
    runs.retain(|id, run| {
        !finished(run)
            || tracked.contains(id)
            || run["automation_id"]
                .as_str()
                .is_some_and(|owner| definitions.contains(owner))
    });
    let mut newest: Vec<(i64, String)> = runs
        .iter()
        .filter(|(id, run)| finished(run) && !tracked.contains(*id))
        .map(|(id, run)| (run["scheduled_ms"].as_i64().unwrap_or(0), id.clone()))
        .collect();
    newest.sort_unstable_by(|a, b| b.cmp(a));
    let today = now_ms.div_euclid(DAY_MS);
    let mut kept: BTreeMap<String, usize> = BTreeMap::new();
    for (rank, (scheduled, id)) in newest.into_iter().enumerate() {
        let owner = runs[&id]["automation_id"].as_str().unwrap_or_default();
        let own = kept.entry(owner.to_owned()).or_default();
        *own += 1;
        if rank < FINISHED || *own <= each {
            continue;
        }
        if scheduled.div_euclid(DAY_MS) < today {
            runs.remove(&id);
        } else if let Some(run) = runs.get_mut(&id) {
            drop_event(run);
        }
    }
}

fn runs(envelope: &mut Value) -> impl Iterator<Item = (&String, &mut Value)> {
    envelope["state"]["occurrences"]
        .as_object_mut()
        .into_iter()
        .flatten()
}

fn finished(run: &Value) -> bool {
    matches!(
        run["status"].as_str(),
        Some("completed" | "failed" | "cancelled")
    )
}

fn drop_event(run: &mut Value) {
    if let Some(run) = run.as_object_mut() {
        run.insert("event".into(), Value::Null);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const NOW: i64 = 1_793_491_200_000;

    fn run(owner: &str, status: &str, scheduled_ms: i64) -> Value {
        json!({"automation_id":owner,"status":status,"scheduled_ms":scheduled_ms,"event":{"id":"e"}})
    }

    #[test]
    fn a_record_over_every_limit_fits_again() {
        let mut receipts = Map::new();
        for n in 0..4096_u64 {
            receipts.insert(
                format!("r{n}"),
                json!({"digest":"d","result":{"revision":n,"result":{"id":"a","prompt":"p".repeat(1000),"memory":"m"}}}),
            );
        }
        let mut occurrences = Map::new();
        for n in 0..5000_i64 {
            occurrences.insert(format!("o{n}"), run("a", "completed", NOW - DAY_MS - n));
        }
        let mut envelope = json!({"receipts":receipts,"pending":[],"state":{
            "definitions":{"a":{"id":"a","prompt":"kept","memory":"kept"}},"occurrences":occurrences}});
        assert!(serde_json::to_vec(&envelope).is_ok_and(|v| v.len() > 3 * 1024 * 1024));
        trim("automation", &mut envelope, NOW);
        assert!(serde_json::to_vec(&envelope).is_ok_and(|v| v.len() < 256 * 1024));
        let kept = envelope["receipts"].as_object().expect("receipts");
        assert_eq!(kept.len(), RECEIPTS);
        assert!(kept.contains_key("r4095") && !kept.contains_key("r3839"));
        assert_eq!(kept["r4095"]["result"]["result"], json!({"id":"a"}));
        let left = envelope["state"]["occurrences"].as_object().expect("runs");
        assert_eq!(left.len(), FINISHED);
        assert!(left.contains_key("o0") && !left.contains_key("o300"));
        // What a person wrote stays.
        assert_eq!(envelope["state"]["definitions"]["a"]["prompt"], "kept");
        assert_eq!(envelope["state"]["definitions"]["a"]["memory"], "kept");
        let once = envelope.clone();
        trim("automation", &mut envelope, NOW);
        assert_eq!(envelope, once);
    }

    #[test]
    fn tracked_unfinished_and_todays_runs_stay() {
        let old = NOW - 10 * DAY_MS;
        let mut occurrences = Map::new();
        for n in 0..400_i64 {
            occurrences.insert(format!("today{n}"), run("a", "completed", NOW + n));
        }
        for (id, value) in [
            ("tracked", run("gone", "completed", old)),
            ("pending", run("gone", "cancelled", old)),
            ("admitted", run("gone", "admitted", old)),
            ("queued", run("a", "queued", old)),
            ("retry", run("a", "retry_wait", old)),
            ("orphan", run("gone", "completed", NOW)),
            ("old", run("a", "failed", old)),
        ] {
            occurrences.insert(id.into(), value);
        }
        let mut envelope = json!({"admission_results":{"tracked":{"run_id":"r"}},
            "pending":[{"occurrence_id":"pending"}],
            "state":{"definitions":{"a":{}},"occurrences":occurrences}});
        trim("automation", &mut envelope, NOW);
        let left = &envelope["state"]["occurrences"];
        for id in ["tracked", "pending", "admitted", "queued", "retry"] {
            assert_eq!(left[id]["event"]["id"], "e", "{id}");
        }
        assert!(left["orphan"].is_null() && left["old"].is_null());
        // The daily cap still counts all 400; only the newest keep their event.
        assert_eq!(left.as_object().map(Map::len), Some(405));
        assert!(left["today0"]["event"].is_null());
        assert_eq!(left["today399"]["event"]["id"], "e");
    }

    #[test]
    fn a_busy_automation_leaves_the_others_their_newest_runs() {
        let mut occurrences = Map::new();
        for n in 0..400_i64 {
            occurrences.insert(
                format!("busy{n}"),
                run("busy", "completed", NOW - DAY_MS - n),
            );
            if n < 30 {
                occurrences.insert(
                    format!("weekly{n}"),
                    run("weekly", "completed", NOW - 7 * DAY_MS - n),
                );
            }
        }
        let mut envelope = json!({"state":{"definitions":{"busy":{},"weekly":{}},
            "occurrences":occurrences}});
        trim("automation", &mut envelope, NOW);
        let left = envelope["state"]["occurrences"].as_object().expect("runs");
        assert_eq!(left.len(), FINISHED + FINISHED_EACH);
        assert!(left.contains_key("weekly19") && !left.contains_key("weekly20"));
        assert_eq!(left["weekly0"]["event"]["id"], "e");
    }

    #[test]
    fn very_many_automations_cannot_fill_the_record_with_finished_runs() {
        let (mut definitions, mut occurrences) = (Map::new(), Map::new());
        for owner in 0..600_i64 {
            let id = format!("ended{owner}");
            for n in 0..20_i64 {
                let mut value = run(&id, "completed", NOW - DAY_MS - owner * 20 - n);
                value["result"] = "x".repeat(300).into();
                occurrences.insert(format!("{id}-{n}"), value);
            }
            definitions.insert(id, json!({"prompt":"kept"}));
        }
        let mut envelope = json!({"state":{"definitions":definitions,"occurrences":occurrences}});
        assert!(size(&envelope) > 3 * 1024 * 1024);
        trim("automation", &mut envelope, NOW);
        let state = &envelope["state"];
        assert_eq!(
            state["occurrences"].as_object().map(Map::len),
            Some(FINISHED)
        );
        assert_eq!(state["definitions"].as_object().map(Map::len), Some(600));
        assert!(size(&envelope) < ROOMY_BYTES);
    }

    #[test]
    fn large_event_data_of_finished_runs_goes_first() {
        let big = json!({"id":"e","text":"x".repeat(20_000)});
        let mut occurrences = Map::new();
        for n in 0..200_i64 {
            let mut value = run("a", if n == 0 { "queued" } else { "completed" }, NOW);
            value["event"] = big.clone();
            occurrences.insert(format!("o{n}"), value);
        }
        let mut envelope = json!({"state":{"definitions":{"a":{}},"occurrences":occurrences}});
        trim("automation", &mut envelope, NOW);
        let left = &envelope["state"]["occurrences"];
        assert_eq!(left.as_object().map(Map::len), Some(200));
        assert_eq!(left["o0"]["event"], big);
        assert!(left["o1"]["event"].is_null());
    }

    #[test]
    fn other_packages_only_lose_old_receipts() {
        let receipts: Map<String, Value> = (0..300_u64)
            .map(|n| {
                (
                    format!("r{n}"),
                    json!({"result":{"revision":n,"result":{"prompt":"p"}}}),
                )
            })
            .collect();
        let state = json!({"occurrences":{"o":run("gone", "completed", 0)}});
        let mut envelope = json!({"receipts":receipts,"state":state.clone()});
        trim("outbound_notifications", &mut envelope, NOW);
        assert_eq!(
            envelope["receipts"].as_object().map(Map::len),
            Some(RECEIPTS)
        );
        assert_eq!(
            envelope["receipts"]["r299"]["result"]["result"]["prompt"],
            "p"
        );
        assert_eq!(envelope["state"], state);
    }
}
