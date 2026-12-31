//! The agent card of A2A: what an agent is, where it is and how to sign in
//! (docs/outside-agents/protocols.md, section 7.1).
use anyhow::Result;
use serde_json::{json, Value};
use webagent_access::outside_access::Settings;
use webagent_access_host_storage::AccessRepositoryStore;
use webagent_app_state::App;
use webagent_outside_agents::{Address, Way};
use webagent_outside_agents_host::visitors_allowed;
use webagent_storage::agent_short_names;

/// What the card of an agent that is open to signed-in people alone says about it.
fn sign_in_name() -> String {
    format!("{} agent", webagent_configuration::brand::name())
}
const SIGN_IN_TEXT: &str = "Sign in to see this agent's details.";

/// What a caller has to know before it names a call-back address; a name, not an address to read.
const CALLBACKS: &str = "A push notification address is registered only after it returned a code: \
    it gets a POST {\"type\":\"verification\",\"challenge\":\"...\"} and must answer 2xx with \
    {\"challenge\":\"<the same>\"} alone. The token is required, whsec_ and the Base64 of 24 to 64 \
    random bytes, and signs every message as Standard Webhooks describe.";

/// The card anyone may read: the full one while visitors may use the agent over A2A, otherwise
/// one that only leads to the sign-in and is the same for an agent that does not exist. `None`
/// while outside agents are off, or for an impossible name.
pub(crate) async fn public(app: &App, origin: Option<&str>, name: &str) -> Result<Option<Value>> {
    let settings = Settings::live(&app.store.read_access_policy()?);
    let address = Address::of_path(&format!("agent/{name}/a2a"));
    let (Some(origin), Some(address)) = (origin.filter(|_| settings.enabled), address) else {
        return Ok(None);
    };
    let url = address.url(origin);
    if let Some(agent) = agent_short_names::agent_of(&app.store.app_pool, name).await? {
        if visitors_allowed(app, &agent, Way::A2a).await? {
            return full(app, origin, &url, &agent).await.map(Some);
        }
    }
    let skill = json!({"id":"sign-in","name":sign_in_name(),"description":SIGN_IN_TEXT,
        "tags":["sign-in"]});
    Ok(Some(card(
        origin,
        &url,
        &sign_in_name(),
        SIGN_IN_TEXT,
        &skill,
    )))
}

/// The card with the name and description of `agent` at `url`, for a caller who may use it.
pub(crate) async fn full(app: &App, origin: &str, url: &str, agent: &str) -> Result<Value> {
    let view = app.store.for_agent(agent).await?;
    let (name, description): (String, String) =
        sqlx::query_as("SELECT name,description FROM agents WHERE id=?")
            .bind(agent)
            .fetch_one(&view.agent_pool)
            .await?;
    let description = match description.trim() {
        "" => format!("An agent on {}.", webagent_configuration::brand::name()),
        text => text.to_owned(),
    };
    let skill = json!({"id":"chat","name":format!("Ask {name}"),"description":description,
        "tags":["chat"]});
    Ok(card(origin, url, &name, &description, &skill))
}

fn card(origin: &str, url: &str, name: &str, description: &str, skill: &Value) -> Value {
    let flow = json!({
        "authorizationUrl":format!("{origin}/oauth/authorize"),
        "tokenUrl":format!("{origin}/oauth/token"),
        "refreshUrl":format!("{origin}/oauth/token"),
        "scopes":{"agent":"Use this agent"},
        "pkceRequired":true});
    json!({
        "name":name,
        "description":description,
        "version":env!("CARGO_PKG_VERSION"),
        "supportedInterfaces":[{"url":url,
            "protocolBinding":"JSONRPC","protocolVersion":"1.0"}],
        "capabilities":{"streaming":true,"pushNotifications":true,"extendedAgentCard":true,
            "extensions":[{"uri":format!("{origin}/agent/extensions/checked-callback/v1"),
                "required":false,"description":CALLBACKS}]},
        "securitySchemes":{"webagent":{"oauth2SecurityScheme":{
            "flows":{"authorizationCode":flow},
            "oauth2MetadataUrl":format!("{origin}/.well-known/oauth-authorization-server")}}},
        "securityRequirements":[{"schemes":{"webagent":{"list":["agent"]}}}],
        "defaultInputModes":["text/plain"],
        "defaultOutputModes":["text/plain"],
        "skills":[skill]})
}
