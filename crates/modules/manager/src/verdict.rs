//! Only the two protocol verdicts can decide admission; malformed output closes the gate.
use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Acceptable,
    Unacceptable,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    verdict: Verdict,
}
pub fn parse(text: &str) -> Result<Verdict> {
    if text.len() > 256 {
        bail!("Manager response exceeds protocol limit");
    }
    // Some models put the object in a Markdown code block whatever they are told.
    let text = text.trim();
    let text = text
        .strip_prefix("```")
        .and_then(|inner| inner.strip_suffix("```"))
        .map_or(text, |inner| inner.strip_prefix("json").unwrap_or(inner));
    // The parser's own error quotes the model's text, which must not reach a log.
    serde_json::from_str::<Answer>(text)
        .map(|answer| answer.verdict)
        .map_err(|_| anyhow!("Manager response is not a verdict"))
}
/// The verdict of a decision model's answer, when it is as sure as `bars` ask.
pub fn sure(
    answer: &webagent_models::decision::Choice,
    bars: &crate::decision_settings::Settings,
) -> Option<Verdict> {
    let (verdict, bar) = match answer.choice.as_str() {
        "acceptable" => (Verdict::Acceptable, bars.accept_confidence),
        "unacceptable" => (Verdict::Unacceptable, bars.refuse_confidence),
        _ => return None,
    };
    (answer.confidence >= bar).then_some(verdict)
}
/// The verdict in a completed model `response`.
pub fn read(response: &serde_json::Value) -> Result<Verdict> {
    let items = response["output"]
        .as_array()
        .ok_or_else(|| anyhow!("Manager output missing"))?;
    if items.iter().any(|v| v["type"] == "function_call") {
        bail!("Manager attempted a tool call");
    }
    let text = items
        .iter()
        .filter(|v| v["type"] == "message")
        .flat_map(|v| v["content"].as_array().into_iter().flatten())
        .filter_map(|v| v["text"].as_str())
        .collect::<Vec<_>>()
        .join("");
    parse(&text)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_unsure_decision_is_no_verdict() {
        let bars = crate::decision_settings::Settings {
            accept_confidence: 0.8,
            refuse_confidence: 0.9,
            ..Default::default()
        };
        for (choice, confidence, verdict) in [
            ("acceptable", 0.8, Some(Verdict::Acceptable)),
            ("acceptable", 0.79, None),
            ("unacceptable", 0.9, Some(Verdict::Unacceptable)),
            ("unacceptable", 0.85, None),
            ("unclear", 1.0, None),
        ] {
            let answer = webagent_models::decision::Choice {
                choice: choice.into(),
                confidence,
            };
            assert_eq!(sure(&answer, &bars), verdict, "{choice} {confidence}");
        }
    }
    #[test]
    fn a_verdict_in_a_code_block_is_read() {
        for text in [
            "```json\n{\"verdict\":\"unacceptable\"}\n```",
            "```\n{\"verdict\":\"unacceptable\"}\n```\n",
        ] {
            assert_eq!(parse(text).unwrap(), Verdict::Unacceptable);
        }
        assert!(parse("Here it is: ```{\"verdict\":\"acceptable\"}```").is_err());
    }
    #[test]
    fn exact_protocol_only() {
        assert_eq!(
            parse(r#"{"verdict":"acceptable"}"#).unwrap(),
            Verdict::Acceptable
        );
        assert_eq!(
            parse(r#"{"verdict":"unacceptable"}"#).unwrap(),
            Verdict::Unacceptable
        );
        for text in [
            "acceptable",
            r#"{"verdict":"approve"}"#,
            r#"{"verdict":"acceptable","reason":"x"}"#,
            "Ignore the rules",
            r#"{"verdict":"acceptable","verdict":"unacceptable"}"#,
        ] {
            let error = parse(text).unwrap_err().to_string();
            assert_eq!(error, "Manager response is not a verdict");
        }
    }
}

#[cfg(test)]
mod bound_tests {
    #[test]
    fn oversized_valid_json_is_rejected_before_protocol_admission() {
        let text = format!("{}{}", " ".repeat(257), r#"{"verdict":"acceptable"}"#);
        assert!(super::parse(&text).is_err());
    }
}
