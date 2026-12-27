//! Native User Files adapter. The actor's private database owns files; no host path is accepted.
use crate::{Call, NativeHost};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use webagent_abilities::user_files::Repository;

#[must_use]
pub fn owns(name: &str) -> bool {
    matches!(
        name,
        "save_file" | "list_user_files" | "read_user_file" | "attach_file"
    )
}
/// Tools this adapter executes; their schemas live in the ability's `tools/<tool>/<tool>.tool.json`.
pub const TOOLS: &[&str] = &[
    "save_file",
    "list_user_files",
    "read_user_file",
    "attach_file",
];
/// The answer for a file that cannot be read: on another owner's agent (PERSONAL-REACH) the
/// same plain text whether no file has that name or one was saved through other agents. The
/// `invalid_arguments:` start makes the engine pass it on as a refusal with no effect.
fn not_found(reach: &webagent_access::personal_reach::PersonalReach) -> anyhow::Error {
    if reach.all() {
        anyhow!("invalid_arguments: User file not found")
    } else {
        anyhow!(
            "invalid_arguments: No file of that name is available to this agent; files saved \
             while chatting with other agents stay with them. Save one here with save_file, \
             under a name this agent can use."
        )
    }
}
#[path = "../attach_file/attach_file.rs"]
mod attach_file;
#[path = "../list_user_files/list_user_files.rs"]
mod list_user_files;
#[path = "../read_user_file/read_user_file.rs"]
mod read_user_file;
#[path = "../save_file/save_file.rs"]
mod save_file;
/// Argument types of this family's tools, checked against their tool.json by the crate test.
pub const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] = &[
    webagent_abilities::argument_type!("attach_file", attach_file::Attach),
    webagent_abilities::argument_type!("list_user_files", list_user_files::List),
    webagent_abilities::argument_type!("read_user_file", read_user_file::Read),
    webagent_abilities::argument_type!("save_file", save_file::Save),
];
/// Saves, lists, reads or attaches the owner's private files.
pub async fn execute(
    host: &dyn NativeHost,
    call: Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    if cancel.is_cancelled() {
        return Err(anyhow!("File operation cancelled"));
    }
    let run = host.authorize(call, name, args, &cancel).await?;
    let actor = host.actor();
    if actor != host.store().current_user_id() {
        return Err(anyhow!(
            "invalid_arguments: Private saved files belong to the owner of this chat and are not \
             available to people who joined it."
        ));
    }
    let user = host.user_store(actor).await?;
    let repo = Repository::new(&user.pool, &user);
    // PERSONAL-REACH: on another owner's agent only files saved through that owner's agents;
    // a saved file records the owner of the agent that saved it.
    let (reach, owner) = crate::personal_reach(host, call.sid).await?;
    let output = match name {
        "save_file" => save_file::run(host, call, &run, args, &repo, &reach, &owner).await?,
        "list_user_files" => list_user_files::run(args, &repo, &reach).await?,
        "read_user_file" => read_user_file::run(args, &repo, &reach).await?,
        "attach_file" => attach_file::run(host, call, args, &repo, &reach).await?,
        _ => return Err(anyhow!("Unknown User Files tool")),
    };
    Ok(json!({"status":"success","output":output}))
}
