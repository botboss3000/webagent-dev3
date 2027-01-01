//! Account ability (`abilities/Core/account`): a signed-in person's own account from a conversation or
//! an outside agent. Every tool calls the handler its page calls, in the person's name, so the page's
//! own checks decide what they see and change. The ability's `agent_access` limits it to the app's own
//! agent and to agents the person owns (docs/account-ability.md).
use anyhow::{anyhow, Result};
use axum::extract::{Path, Query};
use axum::{Extension, Json};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use tokio_util::sync::CancellationToken;
use webagent_abilities::tool_arguments::read;
use webagent_accounts_host::AccountsStore;
use webagent_chat::controls::Action;

use crate::access::identity::{CredentialKind, TEST_PERSONA};
use crate::tools::core_agent_management as agent_management;
use crate::tools::native::agents_called;
use crate::{api, shared_chat, ApiError, App, State};

/// Tools this adapter executes; their schemas live in the ability's `tools/<tool>/<tool>.tool.json`.
pub const TOOLS: &[&str] = webagent_native_catalog::tool_lists::ACCOUNT;

/// Days of usage without `days`.
const USAGE_DAYS: usize = 30;
/// Usage rows listed at most, the largest first.
const USAGE_ROWS: usize = 30;
/// The `model` that returns a chat to its mode's own model.
const MODE_DEFAULT: &str = "default";

/// True when this adapter executes tool `name`.
pub fn owns(name: &str) -> bool {
    TOOLS.contains(&name)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReadArgs {
    about: String,
    #[serde(default)]
    days: Option<usize>,
    #[serde(default)]
    by: Option<String>,
    #[serde(default)]
    find: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChangeArgs {
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    time_zone: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EndArgs {
    kind: String,
    id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ListModelsArgs {
    #[serde(default)]
    session: Option<String>,
    #[serde(default)]
    agent: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChangeModelArgs {
    #[serde(default)]
    session: Option<String>,
    #[serde(default)]
    agent: Option<String>,
    model: String,
    #[serde(default)]
    effort: Option<String>,
}

/// Argument types of this adapter's tools, checked against their tool.json by the root test.
#[cfg(test)]
pub(crate) const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] = &[
    webagent_abilities::argument_type!("read_account", ReadArgs),
    webagent_abilities::argument_type!("change_account", ChangeArgs),
    webagent_abilities::argument_type!("end_account_access", EndArgs),
    webagent_abilities::argument_type!("list_models", ListModelsArgs),
    webagent_abilities::argument_type!("change_model", ChangeModelArgs),
];

/// The person a call works for, as their own page requests carry them.
struct Person {
    app: App,
    identity: Value,
}

impl Person {
    async fn of(app: &App) -> Result<Self> {
        let user = shared_chat::actor(app).to_owned();
        let account = app
            .store
            .account_by_id(&user)
            .await?
            .ok_or_else(|| anyhow!("Account unavailable"))?;
        let principal = crate::access::Principal::from_account(&account)?;
        let credential = if principal.test_account {
            TEST_PERSONA
        } else {
            CredentialKind::Person.name()
        };
        let mut own = app.clone();
        own.store = app.store.for_user(&user).await?;
        own.chat_actor = None;
        own.chat_access = None;
        Ok(Self {
            app: own,
            identity: json!({"_user_id": user, "_role": principal.role,
                "_tier_id": principal.tier_id, "_credential": credential}),
        })
    }

    fn app(&self) -> State<App> {
        State(self.app.clone())
    }

    fn identity(&self) -> Extension<Value> {
        Extension(self.identity.clone())
    }

    async fn read(&self, args: ReadArgs) -> Result<Value, ApiError> {
        match args.about.as_str() {
            "details" => self.details().await,
            "plan" => self.plan().await,
            "usage" => self.usage(args.days, args.by).await,
            "agents" => self.agents(args.find.as_deref().unwrap_or("")).await,
            "sign_ins" => {
                let Json(mut list) =
                    crate::account_authentication::list_auth_sessions(self.app(), self.identity())
                        .await?;
                // A tool call belongs to no browser, so none of them is the current one.
                for one in list["sessions"].as_array_mut().into_iter().flatten() {
                    if let Some(one) = one.as_object_mut() {
                        one.remove("current");
                    }
                }
                Ok(list)
            }
            "connections" => Ok(webagent_outside_agents_host::own_connections(&self.app).await?),
            _ => Err(crate::bad(
                "about must be details, plan, usage, agents, sign_ins or connections",
            )),
        }
    }

    /// The agents the person manages, those with every word of `find`.
    async fn agents(&self, find: &str) -> Result<Value, ApiError> {
        let all = agent_management::request(&self.app, "GET", "/models/agents".into(), json!({}));
        let mut agents: Vec<Value> = all.await?["agents"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|agent| agent["can_manage"] == true)
            .map(|agent| {
                json!({"name": agent["name"], "short_name": agent["short_name"],
                    "description": agent["description"]})
            })
            .collect();
        agents_called::keep(&mut agents, find);
        Ok(json!({ "agents": agents }))
    }

    /// The id of an agent the person named (`agents_called`).
    async fn agent(&self, wanted: &str) -> Result<String, ApiError> {
        agent_management::agent_named(&self.app, None, wanted)
            .await
            .map_err(|refused| {
                let text = refused.to_string();
                crate::bad(text.strip_prefix("invalid_arguments: ").unwrap_or(&text))
            })
    }

    async fn details(&self) -> Result<Value, ApiError> {
        let Json(me) = crate::account_authentication::me(self.app(), self.identity()).await?;
        Ok(
            json!({"username": me["user"], "display_name": me["display_name"],
            "time_zone": me["time_zone"], "administrator": me["is_admin"],
            "status": me["status"]}),
        )
    }

    async fn plan(&self) -> Result<Value, ApiError> {
        let app = Extension(self.app.clone());
        let Json(plan) = crate::owner_dashboard::plan(app, self.identity()).await?;
        Ok(json!({"plan": plan, "billing": self.billing().await?}))
    }

    /// Null in a build without the billing connection, and for a test account.
    #[cfg(all(unix, feature = "server-bins"))]
    async fn billing(&self) -> Result<Value, ApiError> {
        if self.identity["_credential"] == TEST_PERSONA {
            return Ok(Value::Null);
        }
        let app = Extension(self.app.clone());
        let Json(billing) = crate::billing::summary(app, self.identity()).await?;
        Ok(billing)
    }
    #[cfg(not(all(unix, feature = "server-bins")))]
    async fn billing(&self) -> Result<Value, ApiError> {
        Ok(Value::Null)
    }

    /// The person's own usage in the last `days`, one row per model, chat or agent.
    async fn usage(&self, days: Option<usize>, by: Option<String>) -> Result<Value, ApiError> {
        let by = by.unwrap_or_else(|| "models".into());
        let days = days.unwrap_or(USAGE_DAYS);
        let query = Query(api::model_usage::UsageArgs::daily(&by));
        let Json(report) = api::model_usage::analytics(Extension(self.app.clone()), query).await?;
        Ok(usage_rows(&report, days, &by))
    }

    async fn change(&self, args: ChangeArgs) -> Result<Value, ApiError> {
        if args.display_name.is_none() && args.time_zone.is_none() {
            return Err(crate::bad("Give display_name or time_zone"));
        }
        // Checked before anything is saved, so a refused call saved nothing.
        if let Some(zone) = &args.time_zone {
            if !webagent_accounts::valid_time_zone(zone) {
                return Err(crate::bad(
                    "Unknown time zone; use an IANA name such as Europe/Berlin",
                ));
            }
        }
        if let Some(name) = &args.display_name {
            let Json(me) = crate::account_authentication::me(self.app(), self.identity()).await?;
            let body = json!({"display_name": name, "username": me["user"]});
            let _ = crate::account_authentication::update_profile(
                self.app(),
                self.identity(),
                Json(body),
            )
            .await?;
        }
        if let Some(zone) = &args.time_zone {
            let body = json!({"time_zone": zone, "source": "manual"});
            let _ = crate::account_authentication::update_time_zone(
                self.app(),
                self.identity(),
                Json(body),
            )
            .await?;
        }
        self.details().await
    }

    /// `through` is the connection this call came through, if any.
    async fn end(&self, args: EndArgs, through: Option<&str>) -> Result<Value, ApiError> {
        match args.kind.as_str() {
            "sign_in" => {
                let _ = crate::account_authentication::revoke_auth_session(
                    self.app(),
                    self.identity(),
                    Path(args.id),
                )
                .await?;
                Ok(json!({"ended": true}))
            }
            "connection" => {
                webagent_outside_agents_host::end_own(&self.app, &args.id, through).await
            }
            _ => Err(crate::bad("kind must be sign_in or connection")),
        }
    }

    /// The person's own chat `sid`, opened as its page opens it, for a change of its model.
    async fn own_chat(&self, sid: &str) -> Result<App, ApiError> {
        let missing = || crate::bad("That is not one of your chats");
        let chat = shared_chat::scope(self.app.clone(), sid)
            .await
            .map_err(|_| missing())?;
        if !chat
            .chat_access
            .as_ref()
            .is_some_and(|access| access.is_owner())
        {
            return Err(missing());
        }
        crate::chat_config::require(&chat, Action::Model).await?;
        Ok(chat)
    }

    async fn models(&self, args: ListModelsArgs, here: &str) -> Result<Value, ApiError> {
        match (args.session, args.agent) {
            (Some(_), Some(_)) => Err(crate::bad("Give session or agent, not both")),
            (None, Some(agent)) => {
                let agent = self.agent(&agent).await?;
                crate::model_selection_api::default_model(&self.app, &self.identity, &agent).await
            }
            (session, None) => {
                let sid = session.unwrap_or_else(|| here.to_owned());
                let chat = self.own_chat(&sid).await?;
                let Json(controls) = api::chat_controls_get(State(chat), Path(sid.clone())).await?;
                Ok(chat_models(&sid, &controls))
            }
        }
    }

    async fn change_model(
        &self,
        args: ChangeModelArgs,
        here: &str,
        request: &str,
    ) -> Result<Value, ApiError> {
        match (args.session, args.agent) {
            (Some(_), Some(_)) => Err(crate::bad("Give session or agent, not both")),
            (None, Some(agent)) => {
                let agent = self.agent(&agent).await?;
                crate::model_selection_api::set_default_model(
                    &self.app,
                    &self.identity,
                    &agent,
                    &args.model,
                    args.effort,
                )
                .await
            }
            (session, None) => {
                let sid = session.unwrap_or_else(|| here.to_owned());
                let chat = self.own_chat(&sid).await?;
                let Json(controls) =
                    api::chat_controls_get(State(chat.clone()), Path(sid.clone())).await?;
                let body = api::ChatModelBody {
                    entry_id: (args.model != MODE_DEFAULT).then_some(args.model),
                    expected_revision: controls["model"]["revision"].as_u64().unwrap_or(0),
                    client_request_id: request.to_owned(),
                    effort: args.effort,
                };
                let saved =
                    api::chat_model_set(State(chat.clone()), Path(sid.clone()), Json(body)).await;
                let _ = saved?;
                let Json(controls) = api::chat_controls_get(State(chat), Path(sid.clone())).await?;
                Ok(chat_models(&sid, &controls))
            }
        }
    }
}

/// What a chat runs on and may run on, without the rest of its controls.
fn chat_models(sid: &str, controls: &Value) -> Value {
    let models: Vec<Value> = controls["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|model| model["connected"] == true)
        .map(|model| {
            json!({"model": model["entry_id"].as_str().unwrap_or(MODE_DEFAULT),
                "name": model["label"], "efforts": model["efforts"],
                "default_effort": model["default_effort"]})
        })
        .collect();
    json!({"session": sid, "agent": controls["agent_id"],
        "current": {"model": controls["model"]["entry_id"].as_str().unwrap_or(MODE_DEFAULT),
            "effort": controls["model"]["effort"]},
        "models": models})
}

/// The last `days` of a daily usage report added up, one row per series, the largest first.
fn usage_rows(report: &Value, days: usize, by: &str) -> Value {
    let mut sums: Map<String, Value> = Map::new();
    let all = report["days"].as_array().map_or(&[][..], Vec::as_slice);
    for day in &all[all.len().saturating_sub(days)..] {
        for (key, cell) in day["models"].as_object().into_iter().flatten() {
            let sum = sums
                .entry(key.clone())
                .or_insert_with(|| json!({"tokens": 0, "cost_usd": 0.}));
            let tokens = sum["tokens"].as_u64().unwrap_or(0);
            let more = cell["usage_tokens"].as_u64().unwrap_or(0);
            sum["tokens"] = json!(tokens.saturating_add(more));
            sum["cost_usd"] = json!(
                sum["cost_usd"].as_f64().unwrap_or(0.) + cell["cost_usd"].as_f64().unwrap_or(0.)
            );
        }
    }
    let tokens: u64 = sums.values().filter_map(|row| row["tokens"].as_u64()).sum();
    let cost: f64 = sums
        .values()
        .filter_map(|row| row["cost_usd"].as_f64())
        .sum();
    let mut rows: Vec<Value> = sums
        .into_iter()
        .map(|(key, mut row)| {
            row["name"] = report["series_labels"]
                .get(&key)
                .cloned()
                .unwrap_or_else(|| json!(key));
            row["id"] = json!(key);
            row
        })
        .collect();
    rows.sort_by_key(|row| std::cmp::Reverse(row["tokens"].as_u64()));
    let left_out = rows.len().saturating_sub(USAGE_ROWS);
    rows.truncate(USAGE_ROWS);
    json!({"days": days, "by": by, "tokens": tokens, "cost_usd": cost, "rows": rows,
        "rows_left_out": left_out, "own_costs_only": report["own_costs_only"] == true})
}

/// Run one call after the live policy and approval checks.
#[allow(clippy::too_many_arguments)]
pub async fn execute(
    app: &App,
    sid: &str,
    rid: &str,
    generation: &str,
    pending: &str,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    super::core_authority::enter(app, sid, rid, generation, pending, name, args, &cancel).await?;
    let person = Person::of(app).await?;
    let answer = match name {
        "read_account" => person.read(read(name, args)?).await,
        "change_account" => person.change(read(name, args)?).await,
        "end_account_access" => {
            let run = app.run(rid).await?;
            let through = run["outside"]["connection_id"].as_str();
            person.end(read(name, args)?, through).await
        }
        "list_models" => person.models(read(name, args)?, sid).await,
        "change_model" => person.change_model(read(name, args)?, sid, pending).await,
        _ => return Err(anyhow!("Unknown account tool")),
    };
    match answer {
        Ok(output) => Ok(json!({"status": "success", "output": output})),
        // The person's request was refused before anything was saved.
        Err(error) if error.0.is_client_error() => {
            Ok(json!({"status": "error", "no_effect": true, "output": error.1}))
        }
        Err(error) => Err(anyhow!(error.1)),
    }
}

#[cfg(test)]
#[path = "account_tools_tests.rs"]
mod tests;
