//! Image requests retain a durable started receipt before a potentially billable request.
//! Receipt and attachment rules live in `webagent_media::image`; this root-bound adapter supplies
//! authority checks, the media lane, the provider request and attachment publication.
use anyhow::{anyhow, Result};
use axum::extract::Path;
use axum::http::StatusCode;
use axum::Json;
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Digest as _;
use tokio_util::sync::CancellationToken;
use webagent_media::image;
use webagent_models::catalog_switch::neutral;

use crate::api::designer::PaidPicture;
use crate::store::StoreRootExt;
use crate::{api, digest, model_selection, shared_chat, ApiError, App, State};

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

/// The answer in the Chat designer while the Designer has no usable Image model.
const NO_MODEL_HERE: &str = "No image model is set up; I can draw it as a simple picture instead.";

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
    // Said here before anything is looked up; what counts is the same question under the gate below.
    if let PaidPicture::Refused(why) = api::designer::may_generate(app, sid).await? {
        return Ok(image::not_sent(&why));
    }
    // Nothing has been submitted yet, so these failures are definite errors.
    let lane = match api::media_lane::lane_run(app, sid, model_selection::ModelRole::Image).await {
        Ok(lane) => lane,
        // The Designer tells the person this, so it says what still works.
        Err(ApiError(StatusCode::CONFLICT, _)) if api::designer::is_hidden(app, sid).await? => {
            return Ok(image::not_sent(NO_MODEL_HERE));
        }
        Err(error) => return Ok(image::not_sent(neutral(&error.1))),
    };
    let (selection, tokens) = match api::media_lane::lane_selection(app, &lane).await {
        Ok(selected) => selected,
        Err(error) => return Ok(image::not_sent(neutral(&error.1))),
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
        .map_err(|e| anyhow!("{}", neutral(&e.1)))?;
    if current != selection {
        return Err(anyhow!("Image model authority changed"));
    }
    if app.store.get(&receipt).await?.is_some() {
        return Err(anyhow!(
            "Image invocation already started; inspect its receipt"
        ));
    }
    let compact = api::designer::is_hidden(app, sid).await?;
    if let Some(why) = start(app, sid, &receipt, &id, &hash).await? {
        return Ok(image::not_sent(&why));
    }
    let mut request = Box::pin(app.provider.generate_image(
        &selection,
        &tokens,
        &q.prompt,
        compact,
        sid,
        cancel.clone(),
    ));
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
/// Record that the request is about to be sent, and count it for a person with a limited number of them; the reason
/// when they have none left. The caller holds the gate, so two requests at once cannot both take the last place. It
/// stays counted when the provider fails, which may still have cost money.
async fn start(
    app: &App,
    sid: &str,
    receipt: &str,
    id: &str,
    hash: &str,
) -> Result<Option<String>> {
    let mut docs = vec![(
        receipt.to_owned(),
        json!({"digest":hash,"state":"started","attachment_id":id}),
    )];
    match api::designer::may_generate(app, sid).await? {
        PaidPicture::Allowed => {}
        PaidPicture::Counted(designer) => {
            api::designer::forget_old_pictures(app, &designer).await?;
            docs.push(api::designer::picture_record(&designer, receipt));
        }
        PaidPicture::Refused(why) => return Ok(Some(why)),
    }
    app.store
        .atomic_docs_event(
            docs,
            sid,
            "core_image_started",
            &json!({"attachment_id":id}),
        )
        .await?;
    Ok(None)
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

    /// The Designer's owner pays, so a member who used up the day's requests is refused before anything starts.
    #[tokio::test]
    async fn a_member_over_the_picture_limit_gets_no_paid_picture() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let (member, sid, target) = api::designer::tests::member_session(&app, "paysnothing").await;
        let user = member.store.current_user_id().to_owned();
        let own = member.store.agent_authority(&user, &target).await.unwrap();
        assert_eq!(own["can_manage"], true, "{own}");
        let limit = webagent_configuration::designer::member_pictures()[0];
        for n in 0..limit {
            let (key, value) =
                api::designer::picture_record("shared_default", &format!("earlier{n}"));
            member.store.put(&key, &value).await.unwrap();
        }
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
                    .contains("limit of generated pictures"),
                "{out}"
            );
            let receipt = image::receipt_key(&sid, "r", pending);
            assert!(member.store.get(&receipt).await.unwrap().is_none());
        }
    }

    /// Without an Image model the Designer offers a drawing, and the attempt takes no place.
    #[tokio::test]
    async fn without_an_image_model_nothing_is_counted() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let (member, sid, _) = api::designer::tests::member_session(&app, "nomodel").await;
        let args = json!({"prompt": "a croissant"});
        let cancel = CancellationToken::new();
        let out = entered(&member, &sid, "r", "g", "p", &args, cancel)
            .await
            .unwrap();
        assert_eq!(out["status"], "error", "{out}");
        assert!(
            out["output"].as_str().unwrap().contains(NO_MODEL_HERE),
            "{out}"
        );
        let counted = member.store.count("turn:picture/").await;
        assert_eq!(counted.unwrap(), 0);
        let receipt = image::receipt_key(&sid, "r", "p");
        assert!(member.store.get(&receipt).await.unwrap().is_none());
    }

    /// Each started request takes a place, and of two at once only one gets the last.
    #[tokio::test]
    async fn a_started_request_is_counted_and_the_last_place_goes_once() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let (member, sid, _) = api::designer::tests::member_session(&app, "lastplace").await;
        let begin = |n: u32| {
            let (member, sid) = (member.clone(), sid.clone());
            async move {
                let _gate = member.gate.lock().await;
                let receipt = image::receipt_key(&sid, "r", &format!("p{n}"));
                start(&member, &sid, &receipt, "picture", "input")
                    .await
                    .unwrap()
            }
        };
        // Too old for any limit: gone with the next counted request.
        let old = "turn:picture/shared_default:000000000001:old";
        member.store.put(old, &json!(1)).await.unwrap();
        let limit = webagent_configuration::designer::member_pictures()[0];
        for n in 1..limit {
            assert_eq!(begin(n).await, None, "request {n}");
        }
        let (one, two) = tokio::join!(begin(limit), begin(limit + 1));
        assert!(one.is_none() != two.is_none(), "{one:?} {two:?}");
        let counted = member.store.count("turn:picture/shared_default:").await;
        assert_eq!(counted.unwrap(), limit as usize);
        assert!(member.store.get(old).await.unwrap().is_none());
        let last = if one.is_some() { limit } else { limit + 1 };
        let refused = image::receipt_key(&sid, "r", &format!("p{last}"));
        assert!(member.store.get(&refused).await.unwrap().is_none());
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
