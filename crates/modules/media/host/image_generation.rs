//! Image requests retain a durable started receipt before a potentially billable request.
//! Receipt and attachment rules live in `webagent_media::image`; this root-bound adapter supplies
//! authority checks, the media lane, the provider request and attachment publication.
use anyhow::{anyhow, Result};
use axum::extract::Path;
use axum::Json;
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Digest as _;
use tokio_util::sync::CancellationToken;
use webagent_media::image;

use crate::store::StoreRootExt;
use crate::{api, digest, model_selection, shared_chat, App, State};

/// True when this adapter executes tool `name`.
pub fn owns(name: &str) -> bool {
    name == image::TOOL
}
/// Tools this adapter executes; their schemas live in the ability's `tools/<tool>/<tool>.tool.json`.
pub const TOOLS: &[&str] = webagent_native_catalog::tool_lists::IMAGE_GENERATION;
/// Model-facing schemas for [`TOOLS`].
pub fn schemas() -> Vec<Value> {
    crate::tools::folder_schemas(TOOLS)
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Args {
    prompt: String,
}
/// Argument types of this adapter's tools, checked against their tool.json by the root test.
#[cfg(test)]
pub(crate) const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] =
    &[webagent_abilities::argument_type!("generate_image", Args)];

/// Run one `generate_image` call: authority, a durable started receipt, the provider request and
/// attachment publication, rechecking authority after the effect.
pub async fn execute(
    app: &App,
    sid: &str,
    rid: &str,
    generation: &str,
    pending: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    super::core_authority::enter(
        app,
        sid,
        rid,
        generation,
        pending,
        "generate_image",
        args,
        &cancel,
    )
    .await?;
    entered(app, sid, rid, generation, pending, args, cancel).await
}

/// `execute` once the call's authority is checked.
async fn entered(
    app: &App,
    sid: &str,
    rid: &str,
    generation: &str,
    pending: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    let q: Args = serde_json::from_value(args.clone())?;
    if !image::prompt_is_valid(&q.prompt) {
        return Ok(image::not_sent("Image prompt must contain 1..16384 bytes"));
    }
    let receipt = image::receipt_key(sid, rid, pending);
    let id = image::attachment_id(&receipt);
    let hash = digest(args);
    if let Some(saved) = app.store.get(&receipt).await? {
        if saved["digest"] != hash {
            return Err(anyhow!("Image invocation reused with different input"));
        }
        if saved["state"] == "completed" {
            return Ok(json!({"status":"success","output":saved["result"]}));
        }
        if saved["state"] == "generated" {
            return publish(app, sid, &receipt, &id, &hash, &saved).await;
        }
        return Ok(image::uncertain(
            &receipt,
            "Image request may have been submitted. Reconcile this receipt before another \
             generation.",
        ));
    }
    if !api::designer::may_generate(app, sid).await? {
        return Ok(image::not_sent(
            "Only people who manage the Designer agent may make pictures with its paid image model; \
             draw an SVG instead",
        ));
    }
    // Nothing has been submitted yet, so these failures are definite errors.
    let lane = match api::media_lane::lane_run(app, sid, model_selection::ModelRole::Image).await {
        Ok(lane) => lane,
        Err(error) => return Ok(image::not_sent(&error.1.to_string())),
    };
    let (selection, tokens) = match api::media_lane::lane_selection(app, &lane).await {
        Ok(selected) => selected,
        Err(error) => return Ok(image::not_sent(&error.1.to_string())),
    };
    if !webagent_models::transport::image_transport(selection.provider) {
        return Ok(image::not_sent(
            "Assigned Image transport does not support image generation",
        ));
    }
    let gate = app.gate.lock().await;
    super::core_authority::check(
        app,
        sid,
        rid,
        generation,
        pending,
        "generate_image",
        args,
        &cancel,
    )
    .await?;
    let (current, _) = api::media_lane::lane_selection(app, &lane)
        .await
        .map_err(|e| anyhow!(e.1))?;
    if current != selection {
        return Err(anyhow!("Image model authority changed"));
    }
    if app.store.get(&receipt).await?.is_some() {
        return Err(anyhow!(
            "Image invocation already started; inspect its receipt"
        ));
    }
    app.store
        .atomic_docs_event(
            vec![(
                receipt.clone(),
                json!({"digest":hash,"state":"started","attachment_id":id}),
            )],
            sid,
            "core_image_started",
            &json!({"attachment_id":id}),
        )
        .await?;
    let mut request =
        Box::pin(
            app.provider
                .generate_image(&selection, &tokens, &q.prompt, sid, cancel.clone()),
        );
    let mut immediate = None;
    futures_util::future::poll_fn(|cx| {
        if let std::task::Poll::Ready(value) = std::future::Future::poll(request.as_mut(), cx) {
            immediate = Some(value);
        }
        std::task::Poll::Ready(())
    })
    .await;
    drop(gate);
    let generated = match immediate {
        Some(value) => value,
        None => request.await,
    };
    let image =
        match generated {
            Ok(image) => image,
            Err(_) => return Ok(image::uncertain(
                &receipt,
                "Image generation did not complete; do not replay a potentially billable request \
                 without reconciliation.",
            )),
        };
    let bytes = base64::engine::general_purpose::STANDARD.decode(&image.data)?;
    let sha = hex::encode(sha2::Sha256::digest(&bytes));
    let saved = json!({
        "digest": hash,
        "state": "generated",
        "attachment_id": id,
        "sha256": sha,
        "media_type": image.media_type,
        "bytes": bytes.len(),
        "data": image.data,
    });
    app.store.put(&receipt, &saved).await?;
    let output = publish(app, sid, &receipt, &id, &hash, &saved).await?;
    super::core_authority::check(
        app,
        sid,
        rid,
        generation,
        pending,
        "generate_image",
        args,
        &cancel,
    )
    .await?;
    Ok(output)
}
/// Recover attachment publication from saved bytes without making another billable provider request.
async fn publish(
    app: &App,
    sid: &str,
    receipt: &str,
    id: &str,
    hash: &str,
    saved: &Value,
) -> Result<Value> {
    let media = saved["media_type"]
        .as_str()
        .ok_or_else(|| anyhow!("Generated image type unavailable"))?;
    let bytes = base64::engine::general_purpose::STANDARD.decode(
        saved["data"]
            .as_str()
            .filter(|s| s.len() <= image::MAX_RECOVERY_DATA_BYTES)
            .ok_or_else(|| anyhow!("Generated image recovery bytes unavailable"))?,
    )?;
    let sha = hex::encode(sha2::Sha256::digest(&bytes));
    if saved["sha256"] != sha {
        return Err(anyhow!("Generated image recovery digest conflict"));
    }
    if api::uploads::lookup(app, sid, id).await.is_err() {
        let filename = image::generated_filename(media)
            .ok_or_else(|| anyhow!("Generated image type unsupported"))?;
        let upload = json!({
            "client_upload_id": id,
            "name": filename,
            "media_type": media,
            "data": saved["data"],
        });
        let _ = api::uploads::upload(State(app.clone()), Path(sid.to_owned()), Json(upload))
            .await
            .map_err(|e| anyhow!(e.1))?;
    }
    let file = api::uploads::lookup(app, sid, id)
        .await
        .map_err(|e| anyhow!(e.1))?;
    if file["uploader_id"] != shared_chat::actor(app) || file["sha256"] != sha {
        return Err(anyhow!("Generated image attachment identity conflict"));
    }
    let result = json!({
        "attachment": api::uploads::metadata(&file),
        "url": format!("/api/v3/sessions/{sid}/attachments/{id}/content"),
        "role": "Image",
    });
    app.store
        .put(
            receipt,
            &json!({"digest":hash,"state":"completed","result":result}),
        )
        .await?;
    Ok(json!({"status":"success","output":result}))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::uuid;
    use webagent_access_host_storage::AccessRepositoryStore;

    /// A member's own agent is the one being designed, yet the picture would be paid by the Designer's owner.
    #[tokio::test]
    async fn a_member_who_manages_only_the_designed_agent_gets_no_paid_picture() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let (member, sid, target) = api::designer::tests::member_session(&app, "paysnothing").await;
        let user = member.store.current_user_id().to_owned();
        let own = member.store.agent_authority(&user, &target).await.unwrap();
        assert_eq!(own["can_manage"], true, "{own}");
        let args = json!({"prompt": "a croissant"});
        // Asked twice: the refusal holds on every call and leaves nothing started.
        for pending in ["p1", "p2"] {
            let cancel = CancellationToken::new();
            let out = entered(&member, &sid, "r", "g", pending, &args, cancel)
                .await
                .unwrap();
            assert_eq!(out["status"], "error", "{out}");
            assert!(
                out["output"]
                    .as_str()
                    .unwrap()
                    .contains("manage the Designer agent"),
                "{out}"
            );
            let receipt = image::receipt_key(&sid, "r", pending);
            assert!(member.store.get(&receipt).await.unwrap().is_none());
        }
    }

    #[tokio::test]
    async fn stored_image_recovery_publishes_once_and_rejects_preexisting_different_bytes() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let bytes = b"\x89PNG\r\n\x1a\nfixture-image-recovery";
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        let sha = hex::encode(sha2::Sha256::digest(bytes));
        let saved = json!({"data":data,"sha256":sha,"media_type":"image/png"});
        let id = uuid();
        let receipt = format!("receipt:core_image:{sid}:recovery");
        let first = publish(&app, &sid, &receipt, &id, "input", &saved)
            .await
            .unwrap();
        assert_eq!(first["status"], "success");
        assert!(app
            .store
            .get(&receipt)
            .await
            .unwrap()
            .unwrap()
            .get("data")
            .is_none());
        let second = publish(&app, &sid, &receipt, &id, "input", &saved)
            .await
            .unwrap();
        assert_eq!(first, second);
        let wrong = json!({
            "data": base64::engine::general_purpose::STANDARD.encode(b"different"),
            "sha256": hex::encode(sha2::Sha256::digest(b"different")),
            "media_type": "image/png",
        });
        assert!(publish(&app, &sid, &receipt, &id, "input", &wrong)
            .await
            .is_err());
    }
}
