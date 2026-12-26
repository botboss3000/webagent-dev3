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
    // The parser's own error quotes the model's text, which must not reach a log.
    serde_json::from_str::<Answer>(text)
        .map(|answer| answer.verdict)
        .map_err(|_| anyhow!("Manager response is not a verdict"))
}
#[cfg(test)]
mod tests {
    use super::*;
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
