//! Protected account setup: the registration form request.
use crate::{Call, NativeHost};
use anyhow::{anyhow, Result};
use serde::Deserialize;
use serde_json::Value;
use tokio_util::sync::CancellationToken;
/// Whether this family executes tool `name`.
#[must_use]
pub fn owns(name: &str) -> bool {
    name == "register_user"
}
#[path = "../register_user/register_user.rs"]
mod register_user;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Args {}
/// Argument types of this family's tools, checked against their tool.json by the crate test.
pub const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] =
    &[webagent_abilities::argument_type!("register_user", Args)];
/// Run one owner-private account tool at `call`'s position under fresh run authority.
///
/// # Errors
/// When authority, the caller, the arguments or the private record checks fail.
pub async fn execute(
    host: &dyn NativeHost,
    call: Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let run = host.authorize(call, name, args, &cancel).await?;
    if host.actor() != host.store().current_user_id() {
        return Err(anyhow!(
            "invalid_arguments: Private account records belong to the owner of this chat and are not \
             available to people who joined it."
        ));
    }
    let _: Args = serde_json::from_value(args.clone())?;
    let generation = run["generation"]
        .as_str()
        .ok_or_else(|| anyhow!("Run generation missing"))?;
    let call = Call { generation, ..call };
    match name {
        "register_user" => register_user::run(host, call, name, args, cancel).await,
        _ => Err(anyhow!("Unknown Base account tool")),
    }
}
