//! Reply buttons: a choice card under the agent's message whose click sends the
//! label as the user's own next message.
use crate::{human_escalation::text, Call, NativeHost};
use anyhow::{anyhow, bail, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio_util::sync::CancellationToken;
use webagent_host_core::digest;

/// Whether this family executes tool `name`.
#[must_use]
pub fn owns(name: &str) -> bool {
    name == "offer_choices"
}
/// Tools this adapter executes; their schemas live in the ability's `tools/<tool>/<tool>.tool.json`.
pub const TOOLS: &[&str] = &["offer_choices"];
/// Argument types of this family's tools, checked against their tool.json by the crate test.
pub const ARGUMENT_TYPES: &[webagent_abilities::tool_arguments::ArgumentType] =
    &[webagent_abilities::argument_type!(
        "offer_choices",
        ChoiceArgs
    )];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChoiceArgs {
    prompt: String,
    options: Vec<String>,
}

fn choices(id: &str, prompt: &str, options: &[String]) -> Result<Value> {
    if options.is_empty() || options.len() > 8 {
        bail!("Expected 1..8 options");
    }
    let mut clean = Vec::new();
    for (n, option) in options.iter().enumerate() {
        let label = text(option, 80)?;
        if label.is_empty() || label.contains('\n') {
            bail!("Option labels must be one non-empty line");
        }
        clean.push(json!({"id":format!("option-{}",n+1),"label":label}));
    }
    // user_reply: the browser sends the clicked label as the user's own message
    // through normal admission; the card itself carries no authority.
    Ok(
        json!({"id":id,"type":"choice","title":"Choose","placement":"inline","data":{"prompt":text(prompt,200)?,"options":clean},
        "lifecycle":{},"authority":"user_reply"}),
    )
}

/// Whether `card` still waits for the user's answer.
fn open(card: &Value) -> bool {
    card["authority"] == "user_reply"
        && !card["lifecycle"]["user_state"].is_string()
        && card["lifecycle"]["dismissed"] != true
}

/// Run reply-button tool `name` under fresh run authority at `call`'s position.
///
/// A build-time boundary (`webagent_boundary::future`): with `dev-boundaries` on, the body is
/// compiled once, here, not again in every crate that awaits it; off (stable), it is the
/// plain future and inlines as before.
pub fn execute<'a>(
    host: &'a dyn NativeHost,
    call: Call<'a>,
    name: &'a str,
    args: &'a Value,
    cancel: CancellationToken,
) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
    webagent_boundary::future(execute_body(host, call, name, args, cancel))
}

async fn execute_body(
    host: &dyn NativeHost,
    call: Call<'_>,
    name: &str,
    args: &Value,
    cancel: CancellationToken,
) -> Result<Value> {
    if !owns(name) {
        bail!("Unknown reply buttons tool");
    }
    let request: ChoiceArgs = webagent_abilities::tool_arguments::read(name, args)?;
    let (sid, pending) = (call.sid, call.pending_id);
    let run = host.authorize(call, name, args, &cancel).await?;
    let id = format!("choices-{}", &digest(&json!(pending))[..24]);
    let spec = choices(&id, &request.prompt, &request.options)?;
    // A chat shows at most 64 cards; keep headroom for other displays. Answered cards make room.
    let cards = host.chat_components(host.store(), sid).await?;
    if cards.iter().filter(|card| open(&card["component"])).count() >= 48 {
        bail!("This conversation has too many unanswered choice cards; ask in text instead");
    }
    let generation = run["generation"]
        .as_str()
        .ok_or_else(|| anyhow!("Run generation missing"))?;
    let output = host
        .write_artifact(Call { generation, ..call }, "component", &id, 0, &spec)
        .await?;
    Ok(json!({"status":"success","output":output}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn choices_are_bounded_reply_cards() {
        let spec = choices(
            "choices-1",
            "Pick a time",
            &["10:00".into(), "11:30".into()],
        )
        .unwrap();
        assert_eq!(spec["id"], "choices-1");
        assert_eq!(spec["authority"], "user_reply");
        assert_eq!(spec["data"]["options"][1]["label"], "11:30");
        assert!(choices("c", "x", &[]).is_err());
        assert!(choices("c", "x", &["a\nb".into()]).is_err());
        assert!(choices("c", "x", &vec!["a".into(); 9]).is_err());
    }
    #[test]
    fn only_unanswered_cards_count_as_open() {
        let mut card = choices("c", "x", &["a".into()]).unwrap();
        assert!(open(&card));
        card["lifecycle"] = json!({"user_state":"answered"});
        assert!(!open(&card));
        assert!(!open(&json!({"authority":"display_only","lifecycle":{}})));
    }
    #[test]
    fn schemas_match_owned_tools() {
        let names: Vec<_> = crate::schemas(TOOLS)
            .iter()
            .map(|s| s["name"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(names, ["offer_choices"]);
    }
}
