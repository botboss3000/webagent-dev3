//! Model usage for the Models pages: the signed-in user's own runs, or, for the
//! administrator Model Catalog, every user's runs of app catalog models with no
//! agent or session identity. Only numeric public usage leaves here.
//! Clearing history and resetting counters record time markers, and the latest
//! one can be undone; run records, session totals and other users' views are
//! never changed.
use crate::store::session::ChatSessionStoreExt;
use crate::store::StoreRootExt;
use crate::{bad, Api, App, Store};
use axum::{
    extract::{Query, State},
    Extension, Json,
};
use serde::Deserialize;
use std::collections::HashMap;
use webagent_access_host_storage::AccessPolicyStore;
use webagent_accounts_host::AccountsStore;
use webagent_usage::Sample;

#[derive(Deserialize)]
pub(crate) struct UsageArgs {
    interval: Option<String>,
    group_by: Option<String>,
    agent_id: Option<String>,
    model: Option<String>,
    entry_id: Option<String>,
    include_unassigned: Option<String>,
    scope: Option<String>,
    /// Batched totals: a JSON list of `{entry_id, model, include_unassigned}` rows.
    items: Option<String>,
}

/// Usage-history reports load every sample of the caller (or of every user) and
/// pass them to the usage-reports service, so parallel requests multiply memory.
/// One report runs at a time per process; the others wait their turn. Nothing is
/// shared between requests: each one collects and authorizes its own samples.
/// Run views read per database page while collecting samples.
const RUN_PAGE: i64 = 200;

static REPORTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

/// The rows a batched totals request asks for, or None for a single-row request.
fn totals_items(
    args: &UsageArgs,
) -> Result<Option<Vec<webagent_usage::TotalsItem>>, crate::ApiError> {
    let Some(raw) = args.items.as_deref() else {
        return Ok(None);
    };
    let items: Vec<webagent_usage::TotalsItem> =
        serde_json::from_str(raw).map_err(|_| bad("Invalid usage items"))?;
    if items.is_empty() || items.len() > webagent_usage::MAX_TOTALS_ITEMS {
        return Err(bad("Invalid usage items"));
    }
    Ok(Some(items))
}

// Markers live in the application plane: per user and agent, or global for the
// administrator view.
fn reset_key(user: Option<&str>, agent: &str) -> String {
    user.map_or_else(
        || "usage_reset:global".into(),
        |user| format!("usage_reset:{user}:{agent}"),
    )
}

/// Runs with recorded usage, labelled with session titles. With `user`, only runs
/// of agents that user may currently access are counted; administrators pass None.
async fn collect(
    store: &Store,
    user: Option<&str>,
    agent: Option<&str>,
    samples: &mut Vec<Sample>,
    labels: &mut HashMap<String, String>,
) -> anyhow::Result<()> {
    let mut sessions = HashMap::new();
    for archived in [false, true] {
        for summary in store.ordered_sessions_status(archived).await? {
            let Some(id) = summary["id"].as_str() else {
                continue;
            };
            let agent_id = summary["agent_id"].as_str().unwrap_or("shared_default");
            if let Some(title) = summary["title"].as_str().filter(|t| !t.is_empty()) {
                labels.insert(id.to_owned(), title.to_owned());
            }
            sessions.insert(id.to_owned(), agent_id.to_owned());
        }
    }
    let mut admitted = HashMap::new();
    // Read the sealed run views a page at a time and keep only a few numbers of
    // each, so a report never holds every run view at once.
    let mut after = String::new();
    loop {
        let rows: Vec<(String, String, i64, Vec<u8>)> = sqlx::query_as("SELECT r.id,r.session_id,r.updated_at,d.value FROM run_index r JOIN docs d ON d.key='run_view:'||r.id WHERE r.id>? ORDER BY r.id LIMIT ?")
            .bind(&after)
            .bind(RUN_PAGE)
            .fetch_all(&store.pool).await?;
        let Some((last, ..)) = rows.last() else {
            break;
        };
        after = last.clone();
        for (_, session, updated_at, raw) in rows {
            // Background runs without a listed session have no agent to authorize.
            let Some(agent_id) = sessions.get(&session) else {
                continue;
            };
            if agent.is_some_and(|a| a != agent_id) {
                continue;
            }
            if let Some(user) = user {
                if !admitted.contains_key(agent_id) {
                    let allowed = store
                        .live_access(user, agent_id)
                        .await
                        .map(|a| a.admitted())
                        .unwrap_or(false);
                    admitted.insert(agent_id.clone(), allowed);
                }
                if !admitted[agent_id] {
                    continue;
                }
            }
            let view = store.unseal(&raw)?;
            let mut usage = webagent_usage::public(&view["usage"]);
            if !usage.is_object() {
                continue;
            }
            let at = view["updated_at"].as_i64().unwrap_or(updated_at);
            // Compaction calls count under the model that ran them, marked as compaction (D19).
            for share in compaction_shares(&view["compaction_usage"], &mut usage) {
                samples.push(Sample {
                    at,
                    session: session.clone(),
                    agent: agent_id.clone(),
                    entry: share["entry_id"].as_str().unwrap_or("").to_owned(),
                    model: share["model"].as_str().unwrap_or("").to_owned(),
                    usage: webagent_usage::report_fields(&share),
                });
            }
            samples.push(Sample {
                at,
                session,
                agent: agent_id.clone(),
                entry: view["model"]["entry_id"].as_str().unwrap_or("").to_owned(),
                model: view["model"]["model"].as_str().unwrap_or("").to_owned(),
                usage: webagent_usage::report_fields(&usage),
            });
        }
    }
    Ok(())
}

/// The run's compaction usage per model (its view's `compaction_usage`) as usage marked
/// `compaction`, taken out of the run's own `usage` so nothing counts twice.
fn compaction_shares(
    compaction: &serde_json::Value,
    usage: &mut serde_json::Value,
) -> Vec<serde_json::Value> {
    let mut shares = Vec::new();
    for row in compaction
        .as_object()
        .into_iter()
        .flat_map(|rows| rows.values())
    {
        let mut share = serde_json::json!({"entry_id":row["entry_id"],"model":row["model"],
            "compaction":true});
        for field in [
            "input_tokens",
            "output_tokens",
            "cached_input_tokens",
            "cache_write_tokens",
        ] {
            let tokens = row[field].as_u64().unwrap_or(0);
            share[field] = serde_json::json!(tokens);
            usage[field] =
                serde_json::json!(usage[field].as_u64().unwrap_or(0).saturating_sub(tokens));
        }
        let cost = row["known_cost_usd"].as_f64().unwrap_or(0.0);
        share["known_cost_usd"] = serde_json::json!(cost);
        if let Some(total) = usage["known_cost_usd"].as_f64() {
            usage["known_cost_usd"] = serde_json::json!((total - cost).max(0.0));
        }
        shares.push(share);
    }
    shares
}

#[cfg(test)]
mod compaction_share_tests {
    use super::compaction_shares;
    use serde_json::json;

    #[test]
    fn compaction_usage_moves_to_the_model_that_ran_it() {
        let mut usage = json!({"input_tokens":1000,"output_tokens":100,
            "cached_input_tokens":0,"cache_write_tokens":0,"known_cost_usd":1.0});
        let rows = json!({"flash":{"entry_id":"flash","model":"deepseek-flash","calls":1,
            "input_tokens":400,"output_tokens":40,"cached_input_tokens":0,
            "cache_write_tokens":0,"known_cost_usd":0.25}});
        let shares = compaction_shares(&rows, &mut usage);
        assert_eq!(shares.len(), 1);
        assert_eq!(shares[0]["model"], "deepseek-flash");
        assert_eq!(shares[0]["compaction"], true);
        assert_eq!(shares[0]["input_tokens"], 400);
        assert_eq!(usage["input_tokens"], 600);
        assert_eq!(usage["output_tokens"], 60);
        assert_eq!(usage["known_cost_usd"], 0.75);
        assert!(compaction_shares(&serde_json::Value::Null, &mut usage).is_empty());
    }
}

/// One usage-reports call: the markers are applied and the totals or the chart computed
/// in the service, so the samples travel once.
async fn respond(
    args: &UsageArgs,
    samples: &[Sample],
    resets: &HashMap<String, serde_json::Value>,
    labels: &HashMap<String, String>,
    totals: bool,
) -> Api {
    if totals {
        let (items, batch) = match totals_items(args)? {
            Some(items) => (items, true),
            None => (
                vec![webagent_usage::TotalsItem {
                    entry_id: args.entry_id.clone().unwrap_or_default(),
                    model: args.model.clone().unwrap_or_default(),
                    include_unassigned: args.include_unassigned.as_deref() == Some("1"),
                }],
                false,
            ),
        };
        let mut results =
            crate::usage_reports::totals_after_resets(samples, resets, &items).await?;
        if batch {
            return Ok(Json(serde_json::json!({ "results": results })));
        }
        return results
            .pop()
            .map(Json)
            .ok_or_else(|| anyhow::anyhow!("usage-reports returned no totals").into());
    }
    crate::usage_reports::analytics_after_resets(
        samples,
        resets,
        args.interval.as_deref().unwrap_or("day"),
        args.group_by.as_deref().unwrap_or("models"),
        labels,
        crate::now() as i64,
    )
    .await?
    .map(Json)
    .ok_or_else(|| bad("Invalid usage interval or grouping"))
}

async fn own(app: App, args: UsageArgs, totals: bool) -> Api {
    totals_items(&args)?;
    let _turn = REPORTS.acquire().await.map_err(anyhow::Error::from)?;
    let (mut samples, mut labels) = (Vec::new(), HashMap::new());
    let user = app.store.current_user_id();
    collect(
        &app.store,
        Some(user),
        args.agent_id.as_deref(),
        &mut samples,
        &mut labels,
    )
    .await?;
    let mut resets = HashMap::new();
    for sample in &samples {
        if !resets.contains_key(&sample.agent) {
            resets.insert(
                sample.agent.clone(),
                app.store
                    .get(&reset_key(Some(user), &sample.agent))
                    .await?
                    .unwrap_or_default(),
            );
        }
    }
    respond(&args, &samples, &resets, &labels, totals).await
}

/// Catalog model runs of every user, keyed by catalog entry. Agents, sessions and
/// BYO models are their owners' data, so they are neither grouped nor filtered here.
async fn everyone(app: App, mut args: UsageArgs, totals: bool) -> Api {
    if args.group_by.as_deref().is_some_and(|g| g != "models") {
        return Err(bad("The catalog view groups by model only"));
    }
    args.agent_id = None;
    totals_items(&args)?;
    let _turn = REPORTS.acquire().await.map_err(anyhow::Error::from)?;
    let (mut samples, mut labels) = (Vec::new(), HashMap::new());
    // Test accounts' usage stays in their own records but is left out of these totals.
    let tests = app.store.accounts_repository().test_account_ids().await?;
    for user in app
        .store
        .all_user_ids()
        .await?
        .into_iter()
        .filter(|user| !tests.contains(user))
    {
        let mut own = Vec::new();
        collect(
            &app.store.for_user(&user).await?,
            None,
            args.agent_id.as_deref(),
            &mut own,
            &mut labels,
        )
        .await?;
        // Adopted catalog models run as `platform:<catalog entry id>`; each user's
        // other runs are dropped before the next user's are read.
        samples.extend(own.into_iter().filter_map(|sample| {
            let entry = sample.entry.strip_prefix("platform:")?.to_owned();
            Some(Sample {
                session: String::new(),
                agent: String::new(),
                entry,
                ..sample
            })
        }));
    }
    labels.clear();
    // One global marker set; every sample's agent is "".
    let resets = HashMap::from([(
        String::new(),
        app.store
            .get(&reset_key(None, ""))
            .await?
            .unwrap_or_default(),
    )]);
    respond(&args, &samples, &resets, &labels, totals).await
}

async fn mark(app: &App, user: Option<&str>, agent: &str, kind: &str, model: &str) -> Api {
    let key = reset_key(user, agent);
    let resets = app.store.get(&key).await?.unwrap_or_default();
    let Some(resets) =
        crate::usage_reports::mark_reset(&resets, kind, model, crate::now() as i64).await?
    else {
        return Err(bad(if kind == "undo" {
            "Nothing to undo"
        } else {
            "Invalid usage reset"
        }));
    };
    app.store.put(&key, &resets).await?;
    Ok(Json(serde_json::json!({"ok": true})))
}

/// The signed-in user's own markers for one agent they can currently access.
async fn own_mark(app: App, args: UsageArgs, kind: &str) -> Api {
    let user = app.store.current_user_id();
    let agent = args
        .agent_id
        .as_deref()
        .filter(|a| !a.is_empty())
        .ok_or_else(|| bad("agent_id is required"))?;
    if !app
        .store
        .live_access(user, agent)
        .await
        .is_ok_and(|a| a.admitted())
    {
        return Err(crate::ApiError(
            axum::http::StatusCode::FORBIDDEN,
            "Agent access unavailable".into(),
        ));
    }
    mark(
        &app,
        Some(user),
        agent,
        kind,
        args.model.as_deref().unwrap_or(""),
    )
    .await
}

pub(crate) async fn analytics(
    Extension(app): Extension<App>,
    Query(args): Query<UsageArgs>,
) -> Api {
    own(app, args, false).await
}
pub(crate) async fn totals(Extension(app): Extension<App>, Query(args): Query<UsageArgs>) -> Api {
    own(app, args, true).await
}
pub(crate) async fn admin_analytics(State(app): State<App>, Query(args): Query<UsageArgs>) -> Api {
    everyone(app, args, false).await
}
pub(crate) async fn admin_totals(State(app): State<App>, Query(args): Query<UsageArgs>) -> Api {
    everyone(app, args, true).await
}
pub(crate) async fn clear(Extension(app): Extension<App>, Query(args): Query<UsageArgs>) -> Api {
    own_mark(app, args, "model").await
}
pub(crate) async fn reset(Extension(app): Extension<App>, Query(args): Query<UsageArgs>) -> Api {
    let kind = args.scope.clone().unwrap_or_default();
    own_mark(app, args, &kind).await
}
pub(crate) async fn undo(Extension(app): Extension<App>, Query(args): Query<UsageArgs>) -> Api {
    own_mark(app, args, "undo").await
}
pub(crate) async fn admin_clear(State(app): State<App>, Query(args): Query<UsageArgs>) -> Api {
    mark(&app, None, "", "model", args.model.as_deref().unwrap_or("")).await
}
pub(crate) async fn admin_undo(State(app): State<App>) -> Api {
    mark(&app, None, "", "undo", "").await
}
