//! What a reviewed message's pictures and long files mean for its review and for the agent.
use super::*;
use webagent_engine::runtime::images::{MAX_BYTES, MAX_IMAGES};
use webagent_files::attachments::Prepared;
use webagent_manager::configuration::AttachmentRule;

/// Applies the owner's rule for attachments to a message about to be sent for review. `manager`
/// (from [`prepare`]) gets what the review has to know; `prepared` keeps the agent to the reviewed
/// part of a long file. The error is what the sender reads: the message is then not taken at all.
pub(crate) fn admit_attachments(
    manager: &mut Value,
    prepared: &mut Prepared,
) -> std::result::Result<(), String> {
    let has_picture = prepared.pictures().next().is_some();
    if !has_picture && !prepared.has_long_file() {
        return Ok(());
    }
    let settings = config::IncomingMessage::stored(&manager["settings"])
        .map_err(|_| "Your message could not be checked. Try again.")?;
    match settings.attachments {
        AttachmentRule::Refuse => Err(
            "This assistant does not take pictures or long files. Remove them and send your message again."
                .into(),
        ),
        AttachmentRule::Allow => {
            manager["unseen_attachments"] = json!(true);
            Ok(())
        }
        AttachmentRule::Review => {
            prepared.keep_to_shown_text();
            let limits = settings
                .limits
                .applied(&webagent_manager::decision_settings::Settings::live());
            show_pictures(manager, prepared, &limits)
        }
    }
}

/// Has the pictures the agent can see judged by the review models that see images, and by no other.
fn show_pictures(
    manager: &mut Value,
    prepared: &Prepared,
    limits: &webagent_manager::limits::Limits,
) -> std::result::Result<(), String> {
    let pictures: Vec<&Value> = prepared
        .pictures()
        .filter(|record| record["preview"] == true)
        .collect();
    if pictures.is_empty() {
        return Ok(());
    }
    if let Some(candidates) = manager["selection_plan"]["candidates"].as_array_mut() {
        candidates.retain(|candidate| candidate["vision"] == true);
        if candidates.is_empty() {
            return Err(
                "This assistant cannot check pictures. Remove them and describe in words what you need."
                    .into(),
            );
        }
    }
    let bytes: u64 = pictures
        .iter()
        .map(|record| record["bytes"].as_u64().unwrap_or(0).div_ceil(3) * 4)
        .sum();
    // Base64 makes four bytes of three.
    let most_bytes = (u64::from(limits.picture_mb) * 1_048_576 / 3 * 4).min(MAX_BYTES as u64);
    let most = (limits.pictures as usize).min(MAX_IMAGES);
    if pictures.len() > most || bytes > most_bytes {
        return Err(format!(
            "This assistant can check at most {most} pictures, {} MB in all, with one message. Send fewer or smaller ones.",
            limits.picture_mb
        ));
    }
    manager["pictures"] = pictures.iter().map(|record| record["id"].clone()).collect();
    // A decision model reads words only.
    manager["decision_plan"] = Value::Null;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(id: &str, bytes: u64) -> Value {
        json!({"schema_version":3,"id":id,"session_id":"s","run_id":null,"name":"photo.png",
            "media_type":"image/png","bytes":bytes,"sha256":"h","text":"","preview":true})
    }
    fn message(pictures: &[Value], file_chars: usize) -> Prepared {
        let file =
            json!([{"name":"n.txt","media_type":"text/plain","text":"x".repeat(file_chars)}]);
        let file = (file_chars > 0).then_some(&file);
        let mut prepared = webagent_files::attachments::prepare(file, "s", "r").unwrap();
        for record in pictures {
            let id = record["id"].as_str().unwrap();
            prepared.claim_upload(id, record.clone(), "r");
        }
        prepared
    }
    fn plan(rule: &str) -> Value {
        json!({"settings":{"enabled":true,"criteria":"c","attachments":rule},
            "decision_plan":{"candidates":[]},
            "selection_plan":{"candidates":[{"entry_id":"words"},{"entry_id":"sees","vision":true}]}})
    }

    #[test]
    fn pictures_go_only_to_models_that_see_them() {
        let mut manager = plan("review");
        let mut prepared = message(&[picture("a", 3), picture("b", 3)], 0);
        admit_attachments(&mut manager, &mut prepared).unwrap();
        assert_eq!(manager["pictures"], json!(["a", "b"]));
        assert_eq!(
            manager["selection_plan"]["candidates"],
            json!([{"entry_id":"sees","vision":true}])
        );
        assert!(manager["decision_plan"].is_null());
        let mut blind = plan("review");
        blind["selection_plan"]["candidates"] = json!([{"entry_id":"words"}]);
        let refused = admit_attachments(&mut blind, &mut message(&[picture("a", 3)], 0));
        assert!(refused.unwrap_err().contains("cannot check pictures"));
        let many: Vec<Value> = (0..9).map(|n| picture(&n.to_string(), 3)).collect();
        for pictures in [many, vec![picture("a", 16 * 1_048_576)]] {
            let refused = admit_attachments(&mut plan("review"), &mut message(&pictures, 0));
            assert!(refused.unwrap_err().contains("at most 8 pictures, 15 MB"));
        }
    }

    #[test]
    fn the_owner_can_refuse_them_or_let_them_through() {
        for (pictures, chars) in [(vec![picture("a", 3)], 0), (vec![], 16_385)] {
            let mut prepared = message(&pictures, chars);
            let refused = admit_attachments(&mut plan("refuse"), &mut prepared);
            assert!(refused.unwrap_err().contains("does not take pictures"));
            let mut allowed = plan("allow");
            admit_attachments(&mut allowed, &mut prepared).unwrap();
            assert_eq!(allowed["unseen_attachments"], true);
            assert!(allowed["pictures"].is_null() && !allowed["decision_plan"].is_null());
            assert!(prepared.records[0].1["reviewed_chars"].is_null());
        }
        let mut manager = plan("review");
        let mut long = message(&[], 16_385);
        admit_attachments(&mut manager, &mut long).unwrap();
        assert_eq!(long.records[0].1["reviewed_chars"], 16_384);
        assert!(!manager["decision_plan"].is_null());
        // A short file is read whole by reviewer and agent, whatever the rule.
        admit_attachments(&mut plan("refuse"), &mut message(&[], 100)).unwrap();
    }
}
