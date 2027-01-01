//! Model usage for the Models pages: the signed-in user's own runs, or, for the
//! administrator Model Catalog, every user's runs of app catalog models with no
//! agent or session identity. Only numeric public usage leaves here, and what catalog models
//! cost only for administrators.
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
use webagent_access_host_storage::AccessRepositoryStore;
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

impl UsageArgs {
    /// Every day of the caller's own usage, grouped by `group_by`.
    pub(crate) fn daily(group_by: &str) -> Self {
        Self {
            interval: Some("day".into()),
            group_by: Some(group_by.into()),
            agent_id: None,
            model: None,
            entry_id: None,
            include_unassigned: None,
            scope: None,
            items: None,
        }
    }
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

/// Takes the cost of catalog models out of a run's own `usage` and the `shares` already taken out
/// of it. `entry` is the model the run ended with, by which a run from before `own_cost_usd` was
/// kept is judged as a whole.
fn own_costs_only(
    usage: &mut serde_json::Value,
    shares: &mut [serde_json::Value],
    entry: &serde_json::Value,
) {
    use webagent_usage::own_entry;
    let own = |entry: &serde_json::Value| entry.as_str().is_some_and(own_entry);
    let mut in_shares = 0.;
    for share in shares {
        if own(&share["entry_id"]) {
            in_shares += share["known_cost_usd"].as_f64().unwrap_or(0.);
        } else {
            share["known_cost_usd"] = serde_json::json!(0.);
        }
    }
    let cost = match usage["own_cost_usd"].as_f64() {
        Some(cost) => (cost - in_shares).max(0.),
        None if own(entry) => return,
        None => 0.,
    };
    usage["known_cost_usd"] = serde_json::json!(cost);
}

/// Runs with recorded usage, labelled with session titles. With `user`, only runs
/// of agents that user may currently access are counted; administrators pass None.
/// Without `all_costs` a sample costs what own models of it cost.
async fn collect(
    store: &Store,
    user: Option<&str>,
    agent: Option<&str>,
    all_costs: bool,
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
                    // A report by cost and model needs both controls on that agent.
                    use webagent_chat::controls::{Action, Viewer};
                    let allowed = match store.live_access(user, agent_id).await {
                        Ok(access) if access.admitted() => {
                            let held = crate::chat_config::chat(store, agent_id)
                                .await?
                                .held(&Viewer::of(&access));
                            held.allows(Action::Cost) && held.allows(Action::ModelName)
                        }
                        _ => false,
                    };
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
            // Run status calls count under the model that served them.
            let mut shares =
                webagent_usage::take_shares(&view["compaction_usage"], &mut usage, true);
            shares.extend(webagent_usage::take_shares(
                &view["status_usage"],
                &mut usage,
                false,
            ));
            if !all_costs {
                own_costs_only(&mut usage, &mut shares, &view["model"]["entry_id"]);
            }
            for share in shares {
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

/// The message review calls of `agent` as samples marked `review`: numbers only, without a chat
/// or a person. They belong to no run, so they are never counted twice.
async fn reviews(
    store: &Store,
    agent: &str,
    all_costs: bool,
    samples: &mut Vec<Sample>,
) -> anyhow::Result<()> {
    let store = store.for_agent(agent).await?;
    for used in webagent_storage_host::review_usage::all(&store.agent_pool).await? {
        let cost = if all_costs || webagent_usage::own_entry(&used.entry) {
            used.cost
        } else {
            0.
        };
        samples.push(Sample {
            at: used.at,
            session: String::new(),
            agent: agent.to_owned(),
            entry: used.entry,
            model: used.model,
            usage: serde_json::json!({"input_tokens":used.input,"output_tokens":used.output,
                "reported_calls":used.calls,"known_cost_usd":cost,
                "unknown_cost_calls":used.unpriced,"review":true}),
        });
    }
    Ok(())
}

async fn own(app: App, args: UsageArgs, totals: bool) -> Api {
    totals_items(&args)?;
    let _turn = REPORTS.acquire().await.map_err(anyhow::Error::from)?;
    let (mut samples, mut labels) = (Vec::new(), HashMap::new());
    let user = app.store.current_user_id();
    let account = app.store.account_by_id(user).await?;
    let all_costs = account.is_some_and(|account| {
        crate::access::Principal::from_account(&account)
            .is_ok_and(|principal| principal.administrator())
    });
    collect(
        &app.store,
        Some(user),
        args.agent_id.as_deref(),
        all_costs,
        &mut samples,
        &mut labels,
    )
    .await?;
    // Reviews are made for the agent, whoever wrote: shown to those who may edit it.
    if let Some(agent) = args.agent_id.as_deref().filter(|agent| !agent.is_empty()) {
        let rights = app.store.agent_authority(user, agent).await;
        if rights.is_ok_and(|rights| rights["can_manage"] == true) {
            reviews(&app.store, agent, all_costs, &mut samples).await?;
            labels.insert(String::new(), "Message review".into());
        }
    }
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
    let mut answer = respond(&args, &samples, &resets, &labels, totals).await?;
    // The chart says that a catalog model's cost is left out, not nothing.
    if !totals && !all_costs {
        let left_out = |sample: &Sample| !webagent_usage::own_entry(&sample.entry);
        answer.0["own_costs_only"] = samples.iter().any(left_out).into();
    }
    Ok(answer)
}

/// `sample` for the catalog totals, or `None` when it did not use a catalog model. Adopted
/// catalog models run as `platform:<catalog entry id>`.
fn platform(sample: Sample) -> Option<Sample> {
    let entry = sample.entry.strip_prefix("platform:")?.to_owned();
    Some(Sample {
        session: String::new(),
        agent: String::new(),
        entry,
        ..sample
    })
}

/// Catalog model runs and message reviews of every user, keyed by catalog entry. Agents, sessions and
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
        let opened = app.store.for_user(&user).await;
        let opened = webagent_accounts_host::groups::unless_client(&app.store, &user, opened);
        let Some(theirs) = opened.await? else {
            continue;
        };
        let mut own = Vec::new();
        collect(
            &theirs,
            None,
            args.agent_id.as_deref(),
            true,
            &mut own,
            &mut labels,
        )
        .await?;
        // Each user's other runs are dropped before the next user's are read.
        samples.extend(own.into_iter().filter_map(platform));
    }
    for agent in app.store.agent_ids().await? {
        let owner: Option<String> =
            sqlx::query_scalar("SELECT owner_id FROM agent_directory WHERE id=?")
                .bind(&agent)
                .fetch_optional(&app.store.app_pool)
                .await
                .map_err(anyhow::Error::from)?;
        if owner.is_some_and(|owner| tests.contains(&owner)) {
            continue;
        }
        let mut own = Vec::new();
        // A stopped agent cannot be read; the others still count.
        if let Err(error) = reviews(&app.store, &agent, true, &mut own).await {
            tracing::warn!("The review usage of an agent could not be read: {error}");
            continue;
        }
        samples.extend(own.into_iter().filter_map(platform));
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use webagent_storage_host::review_usage::{add, Used};

    fn row(entry: &str, model: &str) -> Query<UsageArgs> {
        let args = json!({"agent_id":"shared_default","entry_id":entry,"model":model});
        Query(serde_json::from_value(args).unwrap())
    }

    /// The agent's managers see what its reviews used, other members do not, and the
    /// administrator's catalog view counts only catalog models.
    #[tokio::test]
    async fn review_calls_are_shown_to_those_who_manage_the_agent() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let agent = app.store.for_agent("shared_default").await.unwrap();
        for (entry, input) in [("own", 10), ("platform:shared", 200)] {
            let used = Used {
                entry,
                model: "judge",
                input,
                output: 1,
                cost: None,
            };
            add(&agent.agent_pool, &used, crate::now() as i64)
                .await
                .unwrap();
        }
        let seen = |totals: Json<serde_json::Value>| totals.0["total_review_tokens"].clone();
        let manager = totals(Extension(app.clone()), row("own", "judge")).await;
        assert_eq!(seen(manager.unwrap()), 11);

        let account = app
            .store
            .create_user_account("usage-member", "fixture-long-password-hash")
            .await
            .unwrap();
        let member = account["user_id"].as_str().unwrap();
        app.store
            .set_agent_membership(
                member,
                "shared_default",
                crate::access::Relationship::Member,
                0,
            )
            .await
            .unwrap();
        let mut theirs = app.clone();
        theirs.store = app.store.for_user(member).await.unwrap();
        let other = totals(Extension(theirs), row("own", "judge")).await;
        assert_eq!(seen(other.unwrap()), 0);

        let catalog = admin_totals(State(app.clone()), row("shared", "judge")).await;
        assert_eq!(seen(catalog.unwrap()), 201);
        let private = admin_totals(State(app), row("own", "judge")).await;
        assert_eq!(seen(private.unwrap()), 0);
    }
}
