//! The configuration composer's API. `POST /config/propose` asks the local inference service
//! (`super::inference`) which setting a request means on the page it was made on,
//! and answers with a card or a pick list, each setting with its description and current value.
//! `POST /config/apply` writes one value the user confirmed, through the owner's existing save:
//! live configuration files through the administrator configuration save (validator, digest
//! fence, broker write), agent settings through the agent identity update (its revision and
//! management check), the per-model compaction limits (trigger, ceiling, output allowance)
//! through the row of the model the agent's chats run on (the live roster's revision fence),
//! an agent's `chat-preferences.json`, model backup policy values and the web chat's
//! appearance through that agent's overlay of that document (the chat module's per-agent
//! overrides, which `reset` removes so the app value applies again),
//! and the display name through the profile update. Nothing else writes.
//! `GET /config/settings` lists every setting a page can change with its current value and
//! revision, for the settings pages' rows; each row saves through `apply`.
use crate::platform_catalog::PlatformModelsStoreExt;
use webagent_access_host_storage::AccessRepositoryStore;

use axum::extract::{Extension, Path, Query};
use axum::http::StatusCode;
use axum::Json;
use serde_json::{json, Map, Value};
use webagent_configuration::catalog;
use webagent_inference::matcher::Setting;
use webagent_inference::values;

use super::inference::ask;
use crate::model_selection::ModelSelectionStoreExt;
use crate::store::StoreRootExt;
use crate::{bad, conflict, Api, ApiError, App, State};

const LIVE_LIMIT: u64 = 4 * 1024 * 1024;
/// Colour names accepted in place of hex for the web chat's colour settings.
const COLOUR_NAMES_FILE: &str = "config/web/colour-names.json";

/// The catalog's descriptors with the owner each came from: the live configuration file, or the
/// store kind for a store owner.
fn descriptors() -> Result<Vec<(Setting, Value, String)>, ApiError> {
    let root = &webagent_configuration::paths::checkout();
    Ok(catalog::load(root)?
        .into_iter()
        .map(|s| {
            let owner = s.config.or(s.store).unwrap_or_default();
            (Setting::from_descriptor(&s.descriptor), s.descriptor, owner)
        })
        .collect())
}

fn forbidden() -> ApiError {
    ApiError(
        StatusCode::FORBIDDEN,
        "You can't change settings on this page".into(),
    )
}

/// The page's layer, after checking the caller may change settings there: the app dashboard
/// needs an administrator, an agent's dashboard someone who manages that agent, and the user's
/// own page a registered account.
async fn page_layer<'a>(app: &App, identity: &Value, page: &'a str) -> Result<&'a str, ApiError> {
    if page == "app" {
        crate::phase3_api::administrator(app, identity).await?;
        return Ok("app");
    }
    if page == "user" {
        return if identity["_role"] == "guest" {
            Err(forbidden())
        } else {
            Ok("user")
        };
    }
    let agent = page
        .strip_prefix("agent:")
        .ok_or_else(|| bad("Unknown page"))?;
    let user = identity["_user_id"].as_str().unwrap_or_default();
    let rights = app
        .store
        .agent_authority(user, agent)
        .await
        .map_err(|_| forbidden())?;
    if rights["can_manage"] != true {
        return Err(forbidden());
    }
    Ok("agent")
}

/// The setting's pointer on `layer`, with its parameters filled in.
fn pointer(
    descriptor: &Value,
    layer: &str,
    params: &Map<String, Value>,
) -> Result<String, ApiError> {
    let key = if layer == "agent" && descriptor.get("agent_pointer").is_some() {
        "agent_pointer"
    } else {
        "pointer"
    };
    let mut pointer = descriptor[key].as_str().unwrap_or_default().to_owned();
    for (name, allowed) in descriptor["parameters"].as_object().into_iter().flatten() {
        let value = params
            .get(name)
            .and_then(Value::as_str)
            .ok_or_else(|| bad(&format!("Choose a {name}")))?;
        if !allowed
            .as_array()
            .is_some_and(|a| a.contains(&json!(value)))
        {
            return Err(bad(&format!("Unknown {name}")));
        }
        pointer = pointer.replace(&format!("{{{name}}}"), value);
    }
    Ok(pointer)
}

/// Where a setting's current value lives on a layer, read with the fence its save checks.
struct Current {
    value: Value,
    /// The whole document the value sits in, as its save takes it.
    document: Value,
    revision: Value,
    /// The administrator configuration id (app layer), identity field or `overlay`
    /// (agent layer).
    target: String,
    /// Where a chat value comes from: `agent` (the agent's override), `app` (the app file's own
    /// value on that surface) or `common` (a surface without its own value shows Common's).
    source: Option<&'static str>,
    /// The app's own value behind an agent override, so "reset" can say what returns.
    inherited: Option<Value>,
}

/// Target of agent-layer values kept in an agent overlay of a live file.
const OVERLAY: &str = "overlay";
/// Target of agent-layer compaction values kept in a model's row on the agent's roster.
const MODEL_ROW: &str = "model_row";

/// The row field an agent-layer `/model_row/...` pointer sets: a per-model compaction limit
/// of the model the agent's chats run on. Only the trigger: the ceiling and output reservation
/// are agent-wide settings of the Model page since the slider card.
fn model_row_field(pointer: &str) -> Option<&'static str> {
    ["trigger_tokens"]
        .into_iter()
        .find(|field| pointer.strip_prefix("/model_row/") == Some(*field))
}

/// The model the agent's chats run on: its default execution mode's model, else its Text model.
fn running_model(
    roster: &webagent_models::model_selection::AgentModels,
    default_mode: Option<&str>,
) -> Option<String> {
    default_mode
        .and_then(|mode| roster.mode_models.get(mode))
        .or_else(|| {
            roster
                .roles
                .get(&webagent_models::model_selection::ModelRole::Standard)
                .map(|appointed| &appointed.entry_id)
        })
        .cloned()
}

/// One row limit as the composer shows it: its effective tokens (a blank row value shows the
/// default for the model's window).
fn row_value(
    row: &webagent_models::compaction::ModelCompaction,
    field: &str,
    window: &webagent_models::compaction::ModelWindow,
    output: Option<usize>,
    settings: &webagent_models::compaction::AgentCompaction,
) -> Value {
    webagent_models::compaction::limits(Some(row), window, output, settings).map_or(
        Value::Null,
        |limits| {
            json!(match field {
                "trigger_tokens" => limits.trigger_tokens,
                "ceiling_tokens" => limits.ceiling_tokens,
                _ => limits.output_tokens,
            })
        },
    )
}

/// `row` with `field` set to `value` tokens, or blank (its default) for `None`.
fn with_row_value(
    mut row: webagent_models::compaction::ModelCompaction,
    field: &str,
    value: Option<&Value>,
) -> Result<webagent_models::compaction::ModelCompaction, ApiError> {
    let tokens = value
        .map(|value| {
            value
                .as_u64()
                .and_then(|tokens| usize::try_from(tokens).ok())
                .ok_or_else(|| bad("Invalid value"))
        })
        .transpose()?;
    match field {
        "trigger_tokens" => row.trigger_tokens = tokens,
        _ => return Err(bad("This setting can't be changed here yet")),
    }
    Ok(row)
}

/// A per-model compaction limit of the model the agent's chats run on, from its row on the live
/// roster; a blank row value shows its default for the model's window.
async fn model_row(
    app: &App,
    identity: &Value,
    page: &str,
    field: &str,
) -> Result<Current, ApiError> {
    let unsupported = || bad("This setting can't be changed here yet");
    let agent = page.trim_start_matches("agent:").to_owned();
    let Json(identity_doc) =
        crate::agents_api::identity(app.clone(), identity.clone(), agent.clone()).await?;
    let catalog = app.store.agent_model_catalog(&agent).await?;
    let roster = catalog.agent_models.get(&agent).ok_or_else(unsupported)?;
    let entry = running_model(roster, identity_doc["default_execution_mode"].as_str())
        .ok_or_else(unsupported)?;
    let published = app.store.models_repository().platform_roster().await?;
    let window = webagent_models::model_draft::windows(
        &catalog,
        roster,
        published.as_ref().and_then(|roster| roster.published()),
    )
    .remove(&entry)
    .ok_or_else(unsupported)?;
    let output =
        crate::context_compaction::Config::read(&app.compaction_config_path)?.output_tokens;
    let row = roster
        .compaction
        .get(&entry)
        .cloned()
        .unwrap_or_default()
        .agent_row();
    // The agent-wide ceiling, output reservation and trigger share set a blank row trigger.
    let settings = crate::agents_api::agent_compaction(app, &agent).await?;
    let blank = with_row_value(row.clone(), field, None)?;
    let overridden = blank != row;
    Ok(Current {
        value: row_value(&row, field, &window, output, &settings),
        document: Value::Null,
        revision: json!({"roster_revision": roster.revision, "entry_id": entry}),
        target: MODEL_ROW.into(),
        source: Some(if overridden { "agent" } else { "app" }),
        inherited: overridden.then(|| row_value(&blank, field, &window, output, &settings)),
    })
}
/// The store owner of an agent's web chat appearance.
const WEB_OWNER: &str = "agent_web_overlay";
/// The web chat's overlay document for the agent-chat API.
const WEB_DOCUMENT: &str = "web";

/// The agent overlay document (`/agents/{id}/chat-config/{document}`) for a live file or store.
fn overlay_document(owner: &str) -> Option<&'static str> {
    if owner == WEB_OWNER {
        return Some(WEB_DOCUMENT);
    }
    [
        ("chat", "chat"),
        ("model_backup", webagent_models::backup_policy::DOCUMENT),
    ]
    .into_iter()
    .find(|(id, _)| super::live_configuration::live(id) == Some(owner))
    .map(|(_, document)| document)
}

/// The agent's web overlay record for an agent page, read once per request: its overlay, the
/// resolved and inherited views, the revision a save checks and any contrast warnings. `caller` is
/// the request's own `App` (scoped to the signed-in person): chat configuration checks the right to
/// manage the agent with its current user, and the router's state is the default user's.
pub(crate) async fn web_record(caller: &App, page: &str) -> Option<Value> {
    let agent = page.strip_prefix("agent:")?;
    let Ok(Json(record)) = crate::chat_config::get(
        Extension(caller.clone()),
        Path((agent.to_owned(), WEB_DOCUMENT.to_owned())),
    )
    .await
    else {
        return None;
    };
    Some(record)
}

/// The whole-look presets, or none when the file can't be read (the web chat still works).
fn looks() -> Vec<webagent_webapp::web_config::Look> {
    webagent_webapp::web_config::looks_live().unwrap_or_default()
}

async fn current(
    app: &App,
    identity: &Value,
    page: &str,
    layer: &str,
    (descriptor, owner): (&Value, &str),
    pointer: &str,
    web: Option<&Value>,
) -> Result<Current, ApiError> {
    let unsupported = || bad("This setting can't be changed here yet");
    match layer {
        "app" => {
            let id = super::live_configuration::id_for_live(app, owner).ok_or_else(unsupported)?;
            let bytes = crate::live_files::current(owner, LIVE_LIMIT)?;
            let document: Value = serde_json::from_slice(&bytes).map_err(anyhow::Error::from)?;
            let own = document.pointer(pointer).cloned();
            let source =
                inherit(descriptor, pointer).map(|_| if own.is_some() { "app" } else { "common" });
            let value = own
                .or_else(|| inherit(descriptor, pointer).and_then(|p| document.pointer(p).cloned()))
                // An absent `optional` setting is not set yet; saving it adds the value.
                .or_else(|| (descriptor["optional"] == true).then_some(Value::Null))
                .ok_or_else(unsupported)?;
            Ok(Current {
                value,
                revision: json!({"digest": webagent_configuration::digest(&document)}),
                document,
                target: id.to_owned(),
                source,
                inherited: None,
            })
        }
        // Values of an overlaid file without an identity field live in the agent's overlay.
        "agent"
            if descriptor.get("agent_pointer").is_none() && overlay_document(owner).is_some() =>
        {
            let document = overlay_document(owner).unwrap_or_default().to_owned();
            let record = match web {
                Some(record) => record.clone(),
                None => {
                    let agent = page.trim_start_matches("agent:").to_owned();
                    let Json(record) = crate::chat_config::get(
                        Extension(app.clone()),
                        Path((agent, document.clone())),
                    )
                    .await?;
                    record
                }
            };
            let revision = json!({"overlay_revision": record["revision"]});
            // A whole-look setting has no key of its own: its value is the preset the overlay
            // holds, or `custom` when it holds something else.
            if descriptor["whole_document"] == true {
                let looks = looks();
                let named = webagent_webapp::web_config::look_of(&looks, &record["overlay"]);
                let source = if named == webagent_webapp::web_config::DEFAULT_LOOK {
                    "app"
                } else {
                    "agent"
                };
                return Ok(Current {
                    value: json!(named),
                    revision,
                    source: Some(source),
                    document: Value::Null,
                    target: OVERLAY.into(),
                    inherited: None,
                });
            }
            let effective = &record["effective"];
            let own_pointer = descriptor["overlay_pointer"].as_str().unwrap_or(pointer);
            let own = effective.pointer(pointer).cloned();
            let source = if record["overlay"].pointer(own_pointer).is_some() {
                "agent"
            } else if own.is_some() {
                "app"
            } else {
                "common"
            };
            let value = own
                .or_else(|| {
                    inherit(descriptor, pointer).and_then(|p| effective.pointer(p).cloned())
                })
                .unwrap_or(Value::Null);
            let inherited = record["inherited"]
                .pointer(pointer)
                .cloned()
                .filter(|_| source == "agent");
            Ok(Current {
                value,
                revision,
                source: Some(source),
                document: Value::Null,
                target: OVERLAY.into(),
                inherited,
            })
        }
        "agent" if model_row_field(pointer).is_some() => {
            model_row(
                app,
                identity,
                page,
                model_row_field(pointer).unwrap_or_default(),
            )
            .await
        }
        "agent" => {
            let agent = page.trim_start_matches("agent:").to_owned();
            let Json(identity_doc) =
                crate::agents_api::identity(app.clone(), identity.clone(), agent).await?;
            let field = pointer.split('/').nth(1).unwrap_or_default().to_owned();
            if !crate::agents_api::IDENTITY_SETTINGS.contains(&field.as_str()) {
                return Err(unsupported());
            }
            Ok(Current {
                value: identity_doc
                    .pointer(pointer)
                    .cloned()
                    .ok_or_else(unsupported)?,
                revision: json!({"revision": identity_doc["revision"]}),
                document: identity_doc,
                target: field,
                source: None,
                inherited: None,
            })
        }
        _ => {
            if descriptor["id"] != "user.display_name" {
                return Err(bad("Personal settings aren't stored yet"));
            }
            let Json(me) = super::me(State(app.clone()), Extension(identity.clone())).await?;
            Ok(Current {
                value: me["display_name"].clone(),
                revision: json!({}),
                document: json!({"username": me["user"]}),
                target: "profile".into(),
                source: None,
                inherited: None,
            })
        }
    }
}

/// A surface pointer's Common fallback (`inherit_pointer`), when this pointer isn't Common's.
fn inherit<'a>(descriptor: &'a Value, pointer: &str) -> Option<&'a str> {
    descriptor["inherit_pointer"]
        .as_str()
        .filter(|common| *common != pointer)
}

/// Set `pointer` in `document`, creating missing objects (or lists before an index) on the way;
/// `None` removes the key or list entry. Lists replace an existing index or append at the end.
fn put_at(document: &mut Value, pointer: &str, value: Option<Value>) -> Result<(), ApiError> {
    let keys: Vec<String> = pointer
        .split('/')
        .skip(1)
        .map(|key| key.replace("~1", "/").replace("~0", "~"))
        .collect();
    let (last, parents) = keys.split_last().ok_or_else(|| bad("Unknown setting"))?;
    let mut node = document;
    for (position, key) in parents.iter().enumerate() {
        let next = parents.get(position + 1).unwrap_or(last);
        node = match node {
            Value::Object(object) => object.entry(key.clone()).or_insert_with(|| {
                if next.parse::<usize>().is_ok() {
                    json!([])
                } else {
                    json!({})
                }
            }),
            Value::Array(list) => {
                let index: usize = key.parse().map_err(|_| bad("Unknown setting"))?;
                list.get_mut(index).ok_or_else(|| bad("Unknown setting"))?
            }
            _ => return Err(bad("Unknown setting")),
        };
    }
    match node {
        Value::Object(object) => match value {
            Some(value) => {
                object.insert(last.clone(), value);
            }
            None => {
                object.remove(last);
            }
        },
        Value::Array(list) => {
            let index: usize = last.parse().map_err(|_| bad("Unknown setting"))?;
            if index > list.len() {
                return Err(bad("Earlier list entries must be set before this one"));
            }
            match value {
                Some(value) if index == list.len() => list.push(value),
                Some(value) => list[index] = value,
                None if index < list.len() => {
                    list.remove(index);
                }
                None => {}
            }
        }
        _ => return Err(bad("Unknown setting")),
    }
    Ok(())
}

/// `{width, unit}` and `{enabled}` values replace only the keys they name.
fn merged(old: &Value, new: &Value) -> Value {
    match (old.as_object(), new.as_object()) {
        (Some(old), Some(new)) => {
            let mut out = old.clone();
            out.extend(new.clone());
            Value::Object(out)
        }
        _ => new.clone(),
    }
}

/// The colour names the chat accepts (`config/web/colour-names.json`), or none when the file
/// can't be read (the validator then refuses a name with its own message).
fn colour_names() -> Map<String, Value> {
    webagent_configuration::live::read(COLOUR_NAMES_FILE, LIVE_LIMIT, |_| Ok(()))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|document| document["names"].as_object().cloned())
        .unwrap_or_default()
}

/// A colour setting's value with colour names replaced by their hex values: one name, or both
/// sides of a `{light, dark}` pair. Tones, ink words and literals pass through; an unknown name
/// is left for the validator to refuse.
fn named_colour(value: &Value) -> Value {
    let names = colour_names();
    let hex = |side: &Value| match side.as_str() {
        Some(name) => names
            .get(&name.trim().to_lowercase())
            .cloned()
            .unwrap_or_else(|| side.clone()),
        None => side.clone(),
    };
    match value {
        Value::String(_) => hex(value),
        Value::Object(pair) if pair.contains_key("light") && pair.contains_key("dark") => {
            let mut out = pair.clone();
            for key in ["light", "dark"] {
                if let Some(side) = out.get(key).cloned() {
                    out.insert(key.to_owned(), hex(&side));
                }
            }
            Value::Object(out)
        }
        _ => value.clone(),
    }
}

/// The overlay's merge patch for a resolved pointer: `/components/...` is the editor view's
/// prefix, the stored overlay starts below it, so the patch nests along the rest. `null` in it
/// removes that key.
fn overlay_patch(pointer: &str, value: Value) -> Value {
    let overlay = pointer.strip_prefix("/components").unwrap_or(pointer);
    let mut patch = value;
    for key in overlay
        .split('/')
        .skip(1)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
    {
        patch = json!({ key.replace("~1", "/").replace("~0", "~"): patch });
    }
    patch
}

/// A colour as a merge patch: the pair keys and the "paint nothing" marker replace each other,
/// so a key the new shape does not use is removed explicitly.
fn colour_patch(current: &Value, next: &Value) -> Value {
    let (Some(old), Some(new)) = (current.as_object(), next.as_object()) else {
        return next.clone();
    };
    let mut patch = new.clone();
    for key in ["light", "dark", webagent_webapp::web_config::NONE_KEY] {
        if !new.contains_key(key) && old.contains_key(key) {
            patch.insert(key.to_owned(), Value::Null);
        }
    }
    Value::Object(patch)
}

/// A relative change applied to the current value, or `None` when the user must pick a value
/// ("bigger" with no amount).
fn resolved(current: &Value, change: &Value) -> Option<Value> {
    let by = change["by"].as_f64()?;
    let (number, wrap) = match current.get("width") {
        Some(width) => (width.as_f64()?, true),
        None => (current.as_f64()?, false),
    };
    let next = match change["op"].as_str()? {
        "add" => number + by,
        "multiply" => number * by,
        _ => return None,
    };
    let next = values::clean(next);
    Some(if wrap {
        merged(current, &json!({"width": next}))
    } else {
        next
    })
}

/// `{"text", "page"}` → the matcher's answer, with descriptions, and for a card the current value,
/// the proposed value and the revision `apply` must send back.
pub(crate) async fn propose(
    State(app): State<App>,
    Extension(caller): Extension<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    let text = body["text"]
        .as_str()
        .ok_or_else(|| bad("Request text required"))?;
    let page = body["page"].as_str().ok_or_else(|| bad("Page required"))?;
    let layer = page_layer(&app, &identity, page).await?;
    let all = descriptors()?;
    let read = |id: &str, pointer: &str| -> Option<Value> {
        let (_, _, owner) = all.iter().find(|(s, ..)| s.id == id)?;
        let bytes = crate::live_files::current(owner, LIVE_LIMIT).ok()?;
        serde_json::from_slice::<Value>(&bytes)
            .ok()?
            .pointer(pointer)
            .cloned()
    };
    // Bounds that depend on related live values.
    let mut limits = Map::new();
    if let Some(max) = read(
        "access.login_protection.address.block_seconds",
        "/login_protection/address/max_block_seconds",
    ) {
        limits.insert("access.login_protection.address.block_seconds".into(), max);
    }
    if let (Some(trigger), Some(summary)) = (
        read("context.compaction.tail_tokens", "/trigger_tokens").and_then(|v| v.as_f64()),
        read("context.compaction.tail_tokens", "/summary_tokens").and_then(|v| v.as_f64()),
    ) {
        limits.insert(
            "context.compaction.tail_tokens".into(),
            json!(trigger - summary - 1.0),
        );
    }
    let agents = app.store.agent_ids().await.unwrap_or_default();
    // The styles an agent invented are not in the catalog: the matcher needs them by name.
    let web = web_record(&caller, page).await;
    let styles: Vec<String> = web
        .as_ref()
        .and_then(|record| record["overlay"]["styles"].as_object())
        .map(|styles| styles.keys().cloned().collect())
        .unwrap_or_default();
    let mut result = ask(json!({"text": text, "page": page, "agents": agents,
        "limits": limits, "styles": styles}))
    .await?;
    // Every setting the answer names: a card's, a pick list's, and each part's of a request
    // with several changes.
    let describe = |id: &Value| {
        all.iter()
            .find(|(s, ..)| *id == s.id.as_str())
            .map(|(s, ..)| json!({"id": s.id, "description": s.description, "layers": s.layers}))
    };
    let parts = result["parts"].as_array().cloned().unwrap_or_default();
    let mut ids: Vec<Value> = Vec::new();
    for answer in std::iter::once(&result).chain(&parts) {
        ids.extend(
            answer["candidates"]
                .as_array()
                .into_iter()
                .flatten()
                .cloned(),
        );
        ids.push(answer["setting"].clone());
    }
    ids.retain(Value::is_string);
    ids.dedup();
    result["settings"] = ids.iter().filter_map(describe).collect();
    // A pick names settings but no value: give its candidates what a save needs, so the user's
    // choice can be saved without another lookup (a colour pair has no card to take a revision
    // from).
    if result["outcome"] == "pick" {
        let found = choices(
            &app,
            &identity,
            page,
            layer,
            &all,
            text,
            web.as_ref(),
            &result,
        )
        .await;
        result["choices"] = json!(found);
    }
    // Each card to confirm gets its review: the request's single change, or every card part.
    if result["outcome"] == "card" {
        result["review"] = review(
            &app,
            &identity,
            page,
            layer,
            &all,
            &limits,
            &result,
            web.as_ref(),
        )
        .await?;
    }
    for (index, part) in parts.iter().enumerate() {
        if part["outcome"] == "card" {
            result["parts"][index]["review"] = review(
                &app,
                &identity,
                page,
                layer,
                &all,
                &limits,
                part,
                web.as_ref(),
            )
            .await?;
        } else if part["outcome"] == "pick" {
            let found = choices(&app, &identity, page, layer, &all, text, web.as_ref(), part).await;
            result["parts"][index]["choices"] = json!(found);
        }
    }
    Ok(Json(result))
}

/// Up to four of a pick's candidates with what a save needs: the parameters the request gives
/// them, their current value and source, and the revision to send back.
async fn choices(
    app: &App,
    identity: &Value,
    page: &str,
    layer: &str,
    all: &[(Setting, Value, String)],
    text: &str,
    web: Option<&Value>,
    answer: &Value,
) -> Vec<Value> {
    let mut found = Vec::new();
    for id in answer["candidates"]
        .as_array()
        .into_iter()
        .flatten()
        .take(4)
    {
        let Some((setting, descriptor, owner)) = all.iter().find(|(s, ..)| id == s.id.as_str())
        else {
            continue;
        };
        let Ok(params) = values::parameters(text, setting) else {
            continue;
        };
        let Ok(pointer) = pointer(descriptor, layer, &params) else {
            continue;
        };
        let Ok(now) = current(
            app,
            identity,
            page,
            layer,
            (descriptor, owner),
            &pointer,
            web,
        )
        .await
        else {
            continue;
        };
        let mut choice = json!({"setting": setting.id, "params": params, "value": now.value,
            "revision": now.revision});
        if let Some(source) = now.source {
            choice["source"] = json!(source);
        }
        if let Some(inherited) = now.inherited {
            choice["inherited"] = inherited;
        }
        found.push(choice);
    }
    found
}

/// A card's current value, proposed value, revision and range check, or why the setting
/// can't be changed on this page.
async fn review(
    app: &App,
    identity: &Value,
    page: &str,
    layer: &str,
    all: &[(Setting, Value, String)],
    limits: &Map<String, Value>,
    card: &Value,
    web: Option<&Value>,
) -> Result<Value, ApiError> {
    let (setting, descriptor, owner) = all
        .iter()
        .find(|(s, ..)| card["setting"] == s.id.as_str())
        .ok_or_else(|| bad("Unknown setting"))?;
    let params = card["params"].as_object().cloned().unwrap_or_default();
    let pointer = pointer(descriptor, layer, &params)?;
    Ok(
        match current(
            app,
            identity,
            page,
            layer,
            (descriptor, owner),
            &pointer,
            web,
        )
        .await
        {
            Ok(now) => {
                let proposed = match card.get("value") {
                    Some(value) => Some(merged(&now.value, value)),
                    None => resolved(&now.value, &card["change"]),
                };
                let limit = limits.get(&setting.id).and_then(Value::as_f64);
                let range = proposed
                    .as_ref()
                    .and_then(|p| values::out_of_range(setting, p, limit));
                let mut review = json!({"current": now.value, "proposed": proposed,
                    "revision": now.revision, "out_of_range": range, "source": now.source});
                // An agent override can be reset: say what the app's own value is.
                if let Some(inherited) = now.inherited {
                    review["inherited"] = inherited;
                }
                review
            }
            Err(ApiError(_, reason)) => json!({"unavailable": reason}),
        },
    )
}

/// Every combination of a descriptor's parameter values (`{"tier": [...]}`); one empty map
/// for a setting without parameters.
fn combinations(parameters: &Value) -> Vec<Map<String, Value>> {
    let mut all = vec![Map::new()];
    for (name, values) in parameters.as_object().into_iter().flatten() {
        let values = values.as_array().cloned().unwrap_or_default();
        all = all
            .into_iter()
            .flat_map(|base| {
                values.iter().map(move |value| {
                    let mut next = base.clone();
                    next.insert(name.clone(), value.clone());
                    next
                })
            })
            .collect();
    }
    all
}

/// `?page=` → every setting the page's layer holds, one entry per parameter value, each with
/// its descriptor, `params`, owner file and either `value` plus the `revision` `apply` must
/// send back, or the reason it can't be changed here (`unavailable`).
pub(crate) async fn settings(
    State(app): State<App>,
    Extension(caller): Extension<App>,
    Extension(identity): Extension<Value>,
    Query(query): Query<std::collections::HashMap<String, String>>,
) -> Api {
    let page = query
        .get("page")
        .map(String::as_str)
        .ok_or_else(|| bad("Page required"))?;
    let layer = page_layer(&app, &identity, page).await?;
    // One web overlay read serves every row of the page.
    let web = web_record(&caller, page).await;
    let mut out = Vec::new();
    for (setting, descriptor, owner) in descriptors()? {
        if !setting.layers.iter().any(|l| l == layer) {
            continue;
        }
        for params in combinations(&descriptor["parameters"]) {
            let mut entry = descriptor.clone();
            if let Some(fields) = entry.as_object_mut() {
                // Matcher wording and storage paths are not for the page.
                for key in ["examples", "pointer", "agent_pointer", "overlay_pointer"] {
                    fields.remove(key);
                }
            }
            entry["owner"] = json!(owner);
            entry["params"] = Value::Object(params.clone());
            // A colour row offers the app's tone names beside a light and dark pair.
            if setting.kind == "colour" {
                entry["tones"] = json!(catalog::COLOUR_TONES);
            }
            let found = match pointer(&descriptor, layer, &params) {
                Ok(pointer) => {
                    current(
                        &app,
                        &identity,
                        page,
                        layer,
                        (&descriptor, owner.as_str()),
                        &pointer,
                        web.as_ref(),
                    )
                    .await
                }
                Err(error) => Err(error),
            };
            match found {
                Ok(now) => {
                    entry["value"] = now.value;
                    entry["revision"] = now.revision;
                    if let Some(source) = now.source {
                        entry["source"] = json!(source);
                    }
                }
                Err(ApiError(_, reason)) => entry["unavailable"] = json!(reason),
            }
            out.push(entry);
        }
    }
    Ok(Json(json!({"page": page, "layer": layer, "settings": out})))
}

/// `{"page", "setting", "value", "params"?, "revision"}` → the owner's save of that one value.
/// `"reset": true` instead of a value removes an agent's chat override.
pub(crate) async fn apply(
    State(app): State<App>,
    Extension(caller): Extension<App>,
    Extension(identity): Extension<Value>,
    Json(body): Json<Value>,
) -> Api {
    let page = body["page"].as_str().ok_or_else(|| bad("Page required"))?;
    let layer = page_layer(&app, &identity, page).await?;
    let all = descriptors()?;
    let (setting, descriptor, owner) = all
        .iter()
        .find(|(s, ..)| body["setting"] == s.id.as_str())
        .ok_or_else(|| bad("Unknown setting"))?;
    if !setting.layers.iter().any(|l| l == layer) {
        return Err(bad("This setting isn't changed on this page"));
    }
    let params = body["params"].as_object().cloned().unwrap_or_default();
    let web = web_record(&caller, page).await;
    let pointer = pointer(descriptor, layer, &params)?;
    let now = current(
        &app,
        &identity,
        page,
        layer,
        (descriptor, owner),
        &pointer,
        web.as_ref(),
    )
    .await?;
    // `null` (or `"reset"`) drops an agent's override; an app surface value resets so Common's
    // applies. Nothing else can be reset.
    let reset = body["reset"] == true
        || (body.get("value").is_some_and(Value::is_null)
            && (now.target == OVERLAY || now.target == MODEL_ROW));
    let resettable = now.target == OVERLAY
        || now.target == MODEL_ROW
        || (layer == "app" && inherit(descriptor, &pointer).is_some());
    if reset && !resettable {
        return Err(bad("Only an agent override or surface value can be reset"));
    }
    let value = if reset {
        Value::Null
    } else {
        let value = body.get("value").ok_or_else(|| bad("Value required"))?;
        // A colour replaces rather than merges: a tone, a pair and "paint nothing" are
        // different shapes of the same value. The tool's "none" is the stored marker, and a
        // colour name ("pink") is stored as its hex value.
        let value = if setting.kind == "colour" {
            match value
                .as_str()
                .map(str::trim)
                .map(str::to_lowercase)
                .as_deref()
            {
                Some("none" | "transparent" | "no fill" | "no colour" | "no color") => {
                    json!({ webagent_webapp::web_config::NONE_KEY: true })
                }
                _ => named_colour(value),
            }
        } else {
            merged(&now.value, value)
        };
        check_kind(setting, &value)?;
        if let Some(limit) = values::out_of_range(setting, &value, None) {
            return Err(bad(&format!("Out of range: {limit}")));
        }
        value
    };
    if body["revision"] != now.revision {
        return Err(conflict("Setting changed; review it again"));
    }
    let mut document = now.document;
    let mut saved = None;
    match layer {
        // A whole look is one merge patch over the agent's overlay; the default look clears it.
        "agent" if now.target == OVERLAY && descriptor["whole_document"] == true => {
            let default = value.as_str() == Some(webagent_webapp::web_config::DEFAULT_LOOK);
            let patch = if reset || default {
                // Every key the overlay holds is removed, so the app's values apply again; only
                // the website chat's layout stays, which is not part of the look.
                let overlay = web
                    .as_ref()
                    .and_then(|record| record["overlay"].as_object());
                let clear: Map<String, Value> = overlay
                    .into_iter()
                    .flat_map(|overlay| overlay.keys())
                    .filter(|key| *key != webagent_webapp::web_config::LAYOUT_COMPONENT)
                    .map(|key| (key.clone(), Value::Null))
                    .collect();
                Value::Object(clear)
            } else {
                let id = value.as_str().ok_or_else(|| bad("Unknown look"))?;
                webagent_webapp::web_config::look(&looks(), id)
                    .map(|look| look.patch.clone())
                    .ok_or_else(|| bad("Unknown look"))?
            };
            let body = serde_json::from_value(
                json!({"patch": patch, "expected_revision": now.revision["overlay_revision"]}),
            )
            .map_err(anyhow::Error::from)?;
            let agent = page.trim_start_matches("agent:").to_owned();
            let document = overlay_document(owner).unwrap_or_default().to_owned();
            saved = Some(
                crate::chat_config::patch(
                    Extension(caller.clone()),
                    Path((agent, document)),
                    Json(body),
                )
                .await?,
            );
        }
        // A model row value saves through the live roster at the revision it was read at.
        "agent" if now.target == MODEL_ROW => {
            let agent = page.trim_start_matches("agent:").to_owned();
            let field = model_row_field(&pointer).unwrap_or_default();
            let entry = now.revision["entry_id"].as_str().unwrap_or_default();
            let new_value = (!reset).then_some(&value);
            // Checked here, so the change below cannot fail inside the roster write.
            with_row_value(Default::default(), field, new_value)?;
            let settings = crate::agents_api::agent_compaction(&app, &agent).await?;
            app.store
                .models_repository()
                .update_model_compaction(
                    &agent,
                    entry,
                    now.revision["roster_revision"].as_u64(),
                    &settings,
                    |row, _| {
                        if let Ok(changed) = with_row_value(row.clone(), field, new_value) {
                            *row = changed;
                        }
                    },
                )
                .await
                .map_err(|error| conflict(&error.to_string()))?;
        }
        "agent" if now.target == OVERLAY => {
            let value = if setting.kind == "colour" {
                colour_patch(&now.value, &value)
            } else {
                value.clone()
            };
            let patch = overlay_patch(&pointer, value);
            let body = serde_json::from_value(
                json!({"patch": patch, "expected_revision": now.revision["overlay_revision"]}),
            )
            .map_err(anyhow::Error::from)?;
            let agent = page.trim_start_matches("agent:").to_owned();
            let document = overlay_document(owner).unwrap_or_default().to_owned();
            saved = Some(
                crate::chat_config::patch(
                    Extension(caller.clone()),
                    Path((agent, document)),
                    Json(body),
                )
                .await?,
            );
        }
        "app" => {
            put_at(&mut document, &pointer, (!reset).then(|| value.clone()))?;
            let save = json!({"expected_digest": now.revision["digest"], "config": document});
            let _saved =
                super::live_configuration::put_config(State(app), Path(now.target), Json(save))
                    .await?;
        }
        "agent" => {
            *document
                .pointer_mut(&pointer)
                .ok_or_else(|| bad("Unknown setting"))? = value.clone();
            let mut field = document[&now.target].take();
            if let Some(fields) = field.as_object_mut() {
                // Read-only parts of the identity view are not part of the update.
                fields.remove("fixed_protocol");
            }
            let update = json!({"revision": now.revision["revision"], now.target.clone(): field});
            let agent = page.trim_start_matches("agent:").to_owned();
            let _saved = crate::agents_api::update_identity(app, identity, agent, update).await?;
        }
        _ => {
            let update = json!({"username": document["username"], "display_name": value});
            let _saved =
                super::update_profile(State(app), Extension(identity), Json(update)).await?;
        }
    }
    let saved = saved.map(|Json(record)| record).unwrap_or(Value::Null);
    let mut answer = json!({"setting": setting.id, "layer": layer, "value": value,
        "previous": now.value});
    // The web chat reports contrast warnings and the value that now applies, so the agent can
    // relay both without another read.
    if let Some(record) = saved.as_object() {
        if let Some(effective) = record.get("effective").filter(|_| !pointer.is_empty()) {
            answer["effective"] = effective
                .pointer(pointer.as_str())
                .cloned()
                .unwrap_or(Value::Null);
            answer["revision"] = record.get("revision").cloned().unwrap_or(Value::Null);
        }
        if let Some(warnings) = record
            .get("warnings")
            .filter(|w| w.as_array().is_some_and(|w| !w.is_empty()))
        {
            answer["warnings"] = warnings.clone();
        }
    }
    Ok(Json(answer))
}

/// The value has the setting's type: a number for numbers, one of its choices, and so on.
fn check_kind(setting: &Setting, value: &Value) -> Result<(), ApiError> {
    let ok = match setting.kind.as_str() {
        "integer" => value.as_i64().is_some(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "enum" => value
            .as_str()
            .is_some_and(|v| setting.choices.iter().any(|c| c == v)),
        "string" => value
            .as_str()
            .is_some_and(|v| !v.trim().is_empty() && v.chars().count() <= 200),
        "length" => {
            value["width"].is_number() && matches!(value["unit"].as_str(), Some("px" | "%"))
        }
        "object" => value.is_object(),
        "colour" => {
            let tone = |value: &Value| {
                value
                    .as_str()
                    .is_some_and(|text| catalog::COLOUR_TONES.contains(&text))
            };
            let pair = value.as_object().is_some_and(|pair| {
                pair.len() == 2
                    && ["light", "dark"]
                        .iter()
                        .all(|key| pair.get(*key).is_some_and(Value::is_string))
            });
            let none = value
                .get(webagent_webapp::web_config::NONE_KEY)
                .and_then(Value::as_bool)
                == Some(true);
            none || tone(value) || pair
        }
        "agent_id" => value
            .as_str()
            .is_some_and(|v| !v.is_empty() && v.len() <= 128),
        _ => false,
    };
    if ok {
        Ok(())
    } else if setting.kind == "colour" {
        Err(bad(
            "A colour is a tone name, a {light, dark} pair of hex values or colour names, or \"none\"",
        ))
    } else {
        Err(bad("Value doesn't fit this setting"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_model_compaction_values_set_the_running_models_row() {
        use webagent_models::compaction::{ModelCompaction, ModelWindow};
        assert_eq!(
            model_row_field("/model_row/trigger_tokens"),
            Some("trigger_tokens")
        );
        assert_eq!(model_row_field("/compaction_thresholds/tail_tokens"), None);
        assert_eq!(model_row_field("/model_row/summarizer"), None);
        let roster: webagent_models::model_selection::AgentModels = serde_json::from_value(
            json!({"agent_id":"a","owner_id":"o","entry_ids":["text","plan"],
                "roles":{"standard":{"entry_id":"text"}},"mode_models":{"plan":"plan"},
                "revision":1}),
        )
        .unwrap();
        assert_eq!(
            running_model(&roster, Some("plan")).as_deref(),
            Some("plan")
        );
        assert_eq!(running_model(&roster, Some("ask")).as_deref(), Some("text"));
        let window = ModelWindow {
            name: "Text".into(),
            context_tokens: Some(200_000),
            max_output_tokens: Some(16_000),
            ..Default::default()
        };
        let row = ModelCompaction::default();
        let wide = webagent_models::compaction::AgentCompaction::default();
        // A blank row shows the default for the window: 60% of its 200,000-token ceiling.
        assert_eq!(
            row_value(&row, "trigger_tokens", &window, None, &wide),
            json!(120_000)
        );
        // The ceiling and output reservation are agent-wide: a row sets neither.
        assert!(with_row_value(row.clone(), "output_tokens", Some(&json!(8_000))).is_err());
        assert_eq!(model_row_field("/model_row/ceiling_tokens"), None);
        let set = with_row_value(row.clone(), "trigger_tokens", Some(&json!(90_000))).unwrap();
        assert_eq!(
            row_value(&set, "trigger_tokens", &window, None, &wide),
            json!(90_000)
        );
        assert_eq!(
            with_row_value(set, "trigger_tokens", None)
                .unwrap()
                .trigger_tokens,
            None
        );
        assert!(with_row_value(row, "trigger_tokens", Some(&json!("many"))).is_err());
    }

    #[test]
    fn changes_resolve_against_current_values() {
        let add = json!({"op": "add", "by": 3});
        assert_eq!(resolved(&json!(14), &add), Some(json!(17)));
        let width = json!({"width": 45, "unit": "%"});
        let half = json!({"op": "multiply", "by": 0.5});
        assert_eq!(
            resolved(&width, &half),
            Some(json!({"width": 22.5, "unit": "%"}))
        );
        assert_eq!(resolved(&json!(14), &json!({"op": "increase"})), None);
        assert_eq!(
            merged(
                &json!({"enabled": false, "voice": "a"}),
                &json!({"enabled": true})
            ),
            json!({"enabled": true, "voice": "a"})
        );
    }

    #[test]
    fn surface_values_are_created_and_removed() {
        let mut doc = json!({"chat_common": {"fade": {"top": 200}}});
        put_at(&mut doc, "/chat_desktop/fade/top", Some(json!(120))).unwrap();
        assert_eq!(doc["chat_desktop"]["fade"]["top"], 120);
        put_at(&mut doc, "/chat_desktop/fade/top", None).unwrap();
        assert_eq!(doc["chat_desktop"]["fade"], json!({}));
        let mut list = json!({"probe": {"schedule_minutes": [5, 15, 30, 60]}});
        put_at(&mut list, "/probe/schedule_minutes/1", Some(json!(20))).unwrap();
        assert_eq!(list["probe"]["schedule_minutes"], json!([5, 20, 30, 60]));
        put_at(&mut list, "/probe/schedule_minutes/4", Some(json!(120))).unwrap();
        assert_eq!(
            list["probe"]["schedule_minutes"],
            json!([5, 20, 30, 60, 120])
        );
        assert!(put_at(&mut list, "/probe/schedule_minutes/6", Some(json!(240))).is_err());
        assert_eq!(
            list["probe"]["schedule_minutes"],
            json!([5, 20, 30, 60, 120])
        );
        let mut empty = json!({});
        put_at(&mut empty, "/probe/schedule_minutes/0", Some(json!(5))).unwrap();
        assert_eq!(empty["probe"]["schedule_minutes"], json!([5]));
        let descriptor = json!({"inherit_pointer": "/chat_common/fade/top"});
        assert_eq!(
            inherit(&descriptor, "/chat_mobile/fade/top"),
            Some("/chat_common/fade/top")
        );
        assert_eq!(inherit(&descriptor, "/chat_common/fade/top"), None);
    }

    #[test]
    fn a_named_colour_is_stored_as_hex_and_a_tone_passes_through() {
        assert_eq!(
            named_colour(&json!({"light": "pink", "dark": "violet"})),
            json!({"light": "#ffc0cb", "dark": "#ee82ee"})
        );
        assert_eq!(named_colour(&json!("Pink")), json!("#ffc0cb"));
        assert_eq!(named_colour(&json!("accent")), json!("accent"));
        assert_eq!(
            named_colour(&json!({"light": "#ffffff", "dark": "#000000"})),
            json!({"light": "#ffffff", "dark": "#000000"})
        );
        // An unknown name is left for the validator to refuse with its own message.
        assert_eq!(
            named_colour(&json!({"light": "chartreuse", "dark": "violet"}))["light"],
            json!("chartreuse")
        );
    }

    #[test]
    fn a_web_value_nests_below_its_component_not_the_view_prefix() {
        assert_eq!(
            overlay_patch("/components/composer/common/surface/fill", json!("accent")),
            json!({"composer": {"common": {"surface": {"fill": "accent"}}}})
        );
        assert_eq!(
            overlay_patch(
                "/components/bubble.user/common/user/surface/fill",
                Value::Null
            ),
            json!({"bubble.user": {"common": {"user": {"surface": {"fill": null}}}}})
        );
        // A chat overlay's pointer is already overlay-shaped.
        assert_eq!(
            overlay_patch("/chat_common/fade/top", json!(12)),
            json!({"chat_common": {"fade": {"top": 12}}})
        );
    }

    #[test]
    fn parameters_expand_to_every_combination() {
        assert_eq!(combinations(&Value::Null), vec![Map::new()]);
        let tiers = combinations(&json!({"tier": ["operator", "basic"]}));
        assert_eq!(
            tiers.iter().map(|m| m["tier"].clone()).collect::<Vec<_>>(),
            [json!("operator"), json!("basic")]
        );
        assert_eq!(combinations(&json!({"a": [1, 2], "b": [3, 4]})).len(), 4);
    }
}
