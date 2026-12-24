//! delete_webhook: revokes one webhook at its expected revision; the revoked record keeps
//! the agent that registered it, so that agent's reach still finds it (PERSONAL-REACH).
use super::{write_call, Args};
use crate::{Call, NativeHost};
use anyhow::{anyhow, Result};
use serde_json::{json, Value};

pub(super) async fn delete(
    host: &dyn NativeHost,
    call: Call<'_>,
    run: &Value,
    id: &str,
    agent: &str,
    q: &Args,
) -> Result<Value> {
    let at = write_call(call, run)?;
    let output = host
        .write_artifact(
            at,
            "core_webhook",
            id,
            q.expected_revision
                .ok_or_else(|| anyhow!("Webhook revision required"))?,
            &json!({"deleted":true,"agent_id":agent}),
        )
        .await?;
    // #462: a token never shown goes with its receiver.
    host.store()
        .delete(&format!("core_webhook_setup:{id}"))
        .await?;
    Ok(json!({"webhook_id":id,"revision":output["revision"],"revoked":true}))
}
