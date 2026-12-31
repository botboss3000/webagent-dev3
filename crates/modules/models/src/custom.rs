//! A provider one person describes themselves: the **Custom** choice of the Models pages. It has no
//! settings file. Its address and format are sealed with the person's own key, so whoever can use
//! the key uses exactly the address it was entered for, and nothing else in the app knows it.
//! Anyone may name an address here, so calls go only to public ones
//! (`webagent_web_egress::public_only`).
use crate::providers::{ApiStyle, Provider as File};
use crate::storage::UserModels;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Which of a person's own providers passed their test: a list of digests in their own database.
const PASSED: &str = "custom_providers_passed";
const MOST_PASSED: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Custom {
    pub base_url: String,
    pub api_style: ApiStyle,
}

impl Custom {
    /// This provider as it may be saved and called; `None` unless it is a named public host over
    /// HTTPS. What the name leads to is checked again for every connection.
    #[must_use]
    pub fn checked(mut self) -> Option<Self> {
        let base = self.base_url.trim().trim_end_matches('/').to_owned();
        // An address written as numbers is never looked up, so no connection would check it.
        let named = reqwest::Url::parse(&base).is_ok_and(|url| url.domain().is_some());
        self.base_url = base;
        (named && self.base_url.len() <= 200 && crate::providers::address(&self.base_url, false))
            .then_some(self)
    }

    /// The provider a sealed credential document belongs to.
    #[must_use]
    pub fn saved(document: &Value) -> Option<Self> {
        Self {
            base_url: document["base_url"].as_str()?.to_owned(),
            api_style: Deserialize::deserialize(&document["api_style"]).ok()?,
        }
        .checked()
    }

    /// The credential document for `api_key`, entered for this provider.
    #[must_use]
    pub fn keyed(&self, api_key: &str) -> Value {
        json!({"api_key":api_key,"host":crate::transport::origin(&self.base_url),
            "base_url":self.base_url,"api_style":self.api_style})
    }

    #[must_use]
    pub fn file(&self) -> File {
        File::custom(&self.base_url, self.api_style)
    }

    fn digest(&self) -> String {
        webagent_configuration::digest(&format!("{:?} {}", self.api_style, self.base_url))
    }

    /// Whether no test of the owner of `db` ever passed at this address and in this format.
    ///
    /// # Errors
    /// The database could not be read.
    pub async fn untested(&self, db: &UserModels) -> Result<bool> {
        Ok(!passed(db).await?.contains(&self.digest()))
    }

    /// Remember that a test of the owner of `db` passed. The caller holds the app's write gate.
    ///
    /// # Errors
    /// The database could not be read or written.
    pub async fn note_passed(&self, db: &UserModels) -> Result<()> {
        let mut known = passed(db).await?;
        let digest = self.digest();
        if known.contains(&digest) {
            return Ok(());
        }
        known.push(digest);
        let extra = known.len().saturating_sub(MOST_PASSED);
        known.drain(..extra);
        db.put(PASSED, &json!(known)).await
    }
}

async fn passed(db: &UserModels) -> Result<Vec<String>> {
    let saved = db.get(PASSED).await?;
    Ok(saved
        .and_then(|list| serde_json::from_value(list).ok())
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom(base_url: &str) -> Custom {
        Custom {
            base_url: base_url.into(),
            api_style: ApiStyle::Openai,
        }
    }

    #[test]
    fn only_a_named_public_https_address_is_taken() {
        let kept = custom(" https://llm.example.com:8443/v1/ ")
            .checked()
            .unwrap();
        assert_eq!(kept.base_url, "https://llm.example.com:8443/v1");
        for refused in [
            "",
            "llm.example.com/v1",
            "http://llm.example.com/v1",
            "https://8.8.8.8/v1",
            "https://10.0.0.1/v1",
            "https://2130706433/v1",
            "https://[2606:4700:4700::1111]/v1",
            "https://localhost/v1",
            "https://printer.local/v1",
            concat!("https://", "user", ":", "word", "@llm.example.com/v1"),
            "https://llm.example.com/v1?a=b",
            "https://llm.example.com/v1#a",
        ] {
            assert_eq!(custom(refused).checked(), None, "{refused}");
        }
    }

    #[test]
    fn a_saved_document_gives_the_same_provider_back() {
        let kept = custom("https://llm.example.com/v1");
        let mut document = kept.keyed("fixture");
        assert_eq!(document["host"], "https://llm.example.com");
        assert_eq!(Custom::saved(&document), Some(kept));
        // A document that names an inner address was not written by this app.
        document["base_url"] = json!("https://127.0.0.1/v1");
        assert_eq!(Custom::saved(&document), None);
        assert_eq!(Custom::saved(&json!({"api_key":"fixture"})), None);
    }

    #[tokio::test]
    async fn a_passed_test_counts_for_its_owner_address_and_format() {
        let fixture = crate::storage::fixtures::Fixture::new().await;
        let repo = fixture.repo();
        let (alice, bob) = (
            repo.user_models("alice").await.unwrap(),
            repo.user_models("bob").await.unwrap(),
        );
        let tested = custom("https://llm.example.com/v1");
        assert!(tested.untested(&alice).await.unwrap());
        tested.note_passed(&alice).await.unwrap();
        tested.note_passed(&alice).await.unwrap();
        assert!(!tested.untested(&alice).await.unwrap());
        assert!(tested.untested(&bob).await.unwrap());
        assert_eq!(passed(&alice).await.unwrap().len(), 1);
        let other = Custom {
            api_style: ApiStyle::Anthropic,
            ..tested
        };
        assert!(other.untested(&alice).await.unwrap());
    }
}
