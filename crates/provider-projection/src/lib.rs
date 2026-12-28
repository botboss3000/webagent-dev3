//! Pure provider projection planning. Returned positions cannot replace host content.
use anyhow::{bail, Result};
use webagent_provider_contracts::{
    ends_step, item_type, profile_for, role, validate_request, validate_result, ProjectionV1,
    RequestV1, ResultV1, SourceGroupV1, TransportV1, CONTRACT_VERSION,
};
/// The service reports the package version attested by its registered descriptor.
pub const IMPLEMENTATION_VERSION: &str = "0.1.1";

// Plan native provider profiles and ordered source groups; Calls provider-contracts validate_request and validate_result.
/// Plan installed provider formatting without files, credentials, network or side effects.
/// The shared host contract validates ordered source coverage before any reconstruction.
pub fn project(request: &RequestV1) -> Result<ResultV1> {
    validate_request(request)?;
    let result = match request {
        RequestV1::Profile { provider, .. } => ResultV1::Profile {
            version: CONTRACT_VERSION,
            profile: profile_for(*provider),
        },
        RequestV1::Project {
            provider,
            input,
            tools,
            ..
        } => {
            let profile = profile_for(*provider);
            if profile.transport == TransportV1::Decision {
                bail!("Provider does not support chat projection");
            }
            let mut groups = Vec::new();
            let mut omitted = Vec::new();
            for (index, item) in input.iter().enumerate() {
                let index = index as u32;
                if profile.transport == TransportV1::Responses {
                    groups.push(SourceGroupV1::ResponseItem {
                        source_index: index,
                    });
                    continue;
                }
                match item_type(item) {
                    "reasoning" => omitted.push(index),
                    "function_call" => {
                        // Calls join the step's text, but never a reply that ended an
                        // earlier step: that message stays as the model already saw it.
                        if let Some(SourceGroupV1::Assistant { calls, .. }) =
                            groups.last_mut().filter(|group| !ended_step(group, input))
                        {
                            calls.push(index);
                        } else {
                            groups.push(SourceGroupV1::Assistant {
                                message: None,
                                calls: vec![index],
                            });
                        }
                    }
                    "function_call_output" => groups.push(SourceGroupV1::ToolResult {
                        source_index: index,
                    }),
                    "message" if role(item) == "assistant" => {
                        groups.push(SourceGroupV1::Assistant {
                            message: Some(index),
                            calls: vec![],
                        })
                    }
                    "message" => groups.push(SourceGroupV1::Message {
                        source_index: index,
                    }),
                    _ => bail!("Unsupported provider input item"),
                }
            }
            ResultV1::Projected {
                version: CONTRACT_VERSION,
                projection: ProjectionV1 {
                    provider: *provider,
                    transport: profile.transport,
                    groups,
                    omitted,
                    tools: (0..tools.len()).map(|index| index as u32).collect(),
                },
            }
        }
    };
    validate_result(request, &result)?;
    Ok(result)
}

/// Whether `group` is a reply that ended an earlier model step (see `ends_step`).
fn ended_step(group: &SourceGroupV1, input: &[serde_json::Value]) -> bool {
    matches!(group, SourceGroupV1::Assistant { message: Some(index), .. }
        if input.get(*index as usize).is_some_and(ends_step))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use webagent_provider_contracts::{
        materialize, CacheControlV1, InstructionRoleV1, MaterializedV1, ProviderIdV1,
    };
    /// Fixtures bind only pure source content; no transport authorization enters planning.
    fn request(provider: ProviderIdV1) -> RequestV1 {
        RequestV1::Project {
            version: 1,
            provider,
            model: "vendor/model".into(),
            instructions: "core".into(),
            input: vec![
                json!({"role":"user","content":"inspect"}),
                json!({"type":"reasoning","id":"rs-fixture","encrypted_content":"opaque-fixture","summary":[]}),
                json!({"role":"assistant","content":"checking"}),
                json!({"type":"function_call","call_id":"call-1","name":"read","arguments":"{}","deepseek_reasoning":"thought"}),
                json!({"type":"function_call_output","call_id":"call-1","output":" exact result "}),
                json!({"role":"developer","content":"live guidance"}),
            ],
            tools: vec![json!({"name":"z_read"}), json!({"name":"a_read"})],
        }
    }
    /// Each transport retains its established role, replay and cache profile for all models.
    #[test]
    fn profiles_are_endpoint_specific_without_new_transports() {
        for provider in [
            ProviderIdV1::OpenaiSubscription,
            ProviderIdV1::Deepseek,
            ProviderIdV1::OpenaiApi,
            ProviderIdV1::AnthropicApi,
            ProviderIdV1::Openrouter,
            ProviderIdV1::Abacus,
            ProviderIdV1::Gemini,
            ProviderIdV1::Groq,
            ProviderIdV1::Together,
            ProviderIdV1::Mistral,
            ProviderIdV1::Fireworks,
            ProviderIdV1::Xai,
            ProviderIdV1::Perplexity,
            ProviderIdV1::Deepinfra,
            ProviderIdV1::Typesafe,
            ProviderIdV1::ClaudeBridge,
            ProviderIdV1::OpencodeBridge,
            ProviderIdV1::MuseBridge,
            ProviderIdV1::FreebuffBridge,
            ProviderIdV1::CodexBridge,
            ProviderIdV1::AntigravityBridge,
            ProviderIdV1::GeminiBridge,
            ProviderIdV1::GrokBridge,
            ProviderIdV1::CopilotBridge,
            ProviderIdV1::Loadtest,
            ProviderIdV1::Local,
        ] {
            let result = project(&RequestV1::Profile {
                version: 1,
                provider,
                model: "fixture".into(),
            })
            .unwrap();
            let ResultV1::Profile { profile, .. } = result else {
                panic!("Profile expected")
            };
            match provider {
                ProviderIdV1::OpenaiSubscription => {
                    assert_eq!(profile.instruction_role, InstructionRoleV1::Developer);
                    assert_eq!(
                        profile.cache_control,
                        CacheControlV1::SubscriptionSessionKey
                    );
                }
                ProviderIdV1::Deepseek => {
                    assert_eq!(profile.instruction_role, InstructionRoleV1::System);
                    assert_eq!(profile.cache_control, CacheControlV1::ImplicitPrefix);
                }
                // Decision models have no chat transport; chat calls to them are refused.
                ProviderIdV1::Typesafe | ProviderIdV1::Local => {
                    assert_eq!(profile.transport, TransportV1::Decision);
                }
                _ => {}
            }
        }
    }
    /// DeepSeek keeps one assistant/tool-call exchange and the original reasoning value.
    #[test]
    fn deepseek_groups_text_calls_and_reasoning_before_the_result() {
        let request = request(ProviderIdV1::Deepseek);
        let result = project(&request).unwrap();
        let ResultV1::Projected { projection, .. } = &result else {
            panic!("Projection expected")
        };
        assert_eq!(projection.omitted, vec![1]);
        assert_eq!(
            projection.groups[1],
            SourceGroupV1::Assistant {
                message: Some(2),
                calls: vec![3]
            }
        );
        assert!(!serde_json::to_string(&result)
            .unwrap()
            .contains("exact result"));
        let MaterializedV1::ChatCompletions { messages, tools } =
            materialize(&request, &result).unwrap()
        else {
            panic!("Compatible expected")
        };
        assert_eq!(messages.len(), 5);
        assert_eq!(messages[2]["reasoning_content"], "thought");
        assert_eq!(messages[2]["content"], "checking");
        assert_eq!(messages[3]["tool_call_id"], "call-1");
        assert_eq!(messages[3]["content"], " exact result ");
        assert_eq!(
            messages[4],
            json!({"role":"system","content":"live guidance"})
        );
        assert_eq!(tools[0]["function"]["name"], "z_read");
        assert_eq!(tools[1]["function"]["name"], "a_read");
    }
    /// A server-added exchange with no stored reasoning still replays an empty
    /// `reasoning_content`, keeping DeepSeek's thinking-mode tool loop valid.
    #[test]
    fn deepseek_server_added_rows_replay_empty_reasoning() {
        let mut request = request(ProviderIdV1::Deepseek);
        let RequestV1::Project { input, .. } = &mut request else {
            unreachable!()
        };
        input.push(json!({"type":"function_call","call_id":"task_list_read-1",
            "name":"task_list_read","arguments":"{\"revision\":13}"}));
        input.push(
            json!({"type":"function_call_output","call_id":"task_list_read-1",
            "output":"revision 13"}),
        );
        let result = project(&request).unwrap();
        let MaterializedV1::ChatCompletions { messages, .. } =
            materialize(&request, &result).unwrap()
        else {
            panic!("Compatible expected")
        };
        let assistant = messages
            .iter()
            .rev()
            .find(|message| message["role"] == "assistant")
            .expect("server-added assistant message");
        assert_eq!(assistant["reasoning_content"], "");
        assert!(assistant["content"].is_null());
    }
    /// A reply the turn-end check sent back stays its own message: the next step's calls do
    /// not join it, so the request before them is resent unchanged (bridge sessions and
    /// provider caches see an append), and its reasoning never meets the next step's.
    #[test]
    fn calls_after_a_step_end_reply_start_their_own_message() {
        let mut request = request(ProviderIdV1::Deepseek);
        let RequestV1::Project { input, .. } = &mut request else {
            unreachable!()
        };
        input.pop();
        input.push(json!({"role":"assistant","content":"done","step_end":true,
            "deepseek_reasoning":"first"}));
        input.push(
            json!({"type":"function_call","call_id":"call-2","name":"read",
            "arguments":"{}","deepseek_reasoning":"second"}),
        );
        let result = project(&request).unwrap();
        let ResultV1::Projected { projection, .. } = &result else {
            panic!("Projection expected")
        };
        assert_eq!(
            projection.groups[3..],
            [
                SourceGroupV1::Assistant {
                    message: Some(5),
                    calls: vec![]
                },
                SourceGroupV1::Assistant {
                    message: None,
                    calls: vec![6]
                },
            ]
        );
        let MaterializedV1::ChatCompletions { messages, .. } =
            materialize(&request, &result).unwrap()
        else {
            panic!("Compatible expected")
        };
        assert_eq!(
            messages[4],
            json!({"role":"assistant","content":"done","reasoning_content":"first"})
        );
        assert_eq!(messages[5]["tool_calls"][0]["id"], "call-2");
        assert_eq!(messages[5]["reasoning_content"], "second");
    }
    /// Subscription replay preserves opaque Responses reasoning but removes foreign private fields.
    #[test]
    fn subscription_keeps_responses_items_and_native_developer_placement() {
        let mut request = request(ProviderIdV1::OpenaiSubscription);
        let RequestV1::Project { input, .. } = &mut request else {
            unreachable!()
        };
        input[0]["author_id"] = json!("internal-author");
        input[2]["reasoning_content"] = json!("foreign");
        input[2]["step_end"] = json!(true);
        let result = project(&request).unwrap();
        let MaterializedV1::Responses {
            instructions,
            input,
            tools,
        } = materialize(&request, &result).unwrap()
        else {
            panic!("Responses expected")
        };
        assert_eq!(instructions, "core");
        assert_eq!(input[1]["encrypted_content"], "opaque-fixture");
        assert!(input[0].get("author_id").is_none());
        assert!(input[2].get("reasoning_content").is_none());
        assert!(input[2].get("step_end").is_none());
        assert!(input[3].get("deepseek_reasoning").is_none());
        assert_eq!(input[3]["arguments"], "{}");
        assert_eq!(input[5]["role"], "developer");
        assert_eq!(tools[0]["name"], "z_read");
    }
    /// Compatible endpoints do not inherit or validate another provider's private reasoning.
    #[test]
    fn other_compatible_endpoints_exclude_foreign_reasoning() {
        let mut request = request(ProviderIdV1::Openrouter);
        let RequestV1::Project { input, .. } = &mut request else {
            unreachable!()
        };
        input[3]["deepseek_reasoning"] = json!(42);
        let result = project(&request).unwrap();
        let MaterializedV1::ChatCompletions { messages, .. } =
            materialize(&request, &result).unwrap()
        else {
            panic!("Compatible expected")
        };
        assert!(messages
            .iter()
            .all(|message| message.get("reasoning_content").is_none()));
        assert_eq!(messages[2]["tool_calls"][0]["function"]["arguments"], "{}");
    }
    /// Media references are transformed structurally; no component fetch or URL selection occurs.
    #[test]
    fn compatible_media_preserves_the_original_image_reference() {
        let mut request = request(ProviderIdV1::Deepseek);
        let RequestV1::Project { input, .. } = &mut request else {
            unreachable!()
        };
        input[0]["content"] = json!([
            {"type":"input_text","text":"look"},
            {"type":"input_image","image_url":"https://example.invalid/image.png"},
        ]);
        let result = project(&request).unwrap();
        let MaterializedV1::ChatCompletions { messages, .. } =
            materialize(&request, &result).unwrap()
        else {
            panic!("Compatible expected")
        };
        assert_eq!(
            messages[1]["content"],
            json!([
                {"type":"text","text":"look"},
                {"type":"image_url","image_url":{"url":"https://example.invalid/image.png"}},
            ])
        );
    }
    /// Malformed/conflicting DeepSeek replay cannot produce a reference plan.
    #[test]
    fn malformed_and_conflicting_reasoning_fail_before_materialization() {
        let mut request = request(ProviderIdV1::Deepseek);
        let RequestV1::Project { input, .. } = &mut request else {
            unreachable!()
        };
        input[2]["deepseek_reasoning"] = json!("different");
        assert!(project(&request).is_err());
        let RequestV1::Project { input, .. } = &mut request else {
            unreachable!()
        };
        input[2]["deepseek_reasoning"] = json!(42);
        assert!(project(&request).is_err());
    }
}
