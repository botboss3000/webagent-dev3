//! Manager settings IO, durable admission and bounded System-model review.
pub mod configuration;
pub mod decision_settings;
pub mod incoming_message;
pub mod limits;
pub mod verdict;
pub mod written;
pub use verdict::Verdict;

pub mod repository;
pub mod runtime;
pub mod scheduler;
pub mod settings;
pub mod storage;
pub fn public(
    record: &serde_json::Value,
    usage: impl FnOnce(&serde_json::Value) -> serde_json::Value,
) -> serde_json::Value {
    let mut view = serde_json::json!({"review_id":record["id"],"gate":"incoming_message","status":record["status"],"verdict":record["verdict"],"error":record["error"],"usage":usage(&record["usage"]),"run_id":if record["status"]=="acceptable"{record["id"].clone()}else{serde_json::Value::Null}});
    if let Some(notice) = refusal(record) {
        view["notice"] = notice.into();
    }
    view
}
/// The owner's own words for a refused message, as the sender may read them.
pub fn refusal(record: &serde_json::Value) -> Option<&str> {
    (record["status"] == "unacceptable")
        .then(|| record["settings"]["rejection"].as_str().map(str::trim))
        .flatten()
        .filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests;

/// One answered call of a review model, for the agent's usage.
#[derive(Clone, Copy, Debug)]
pub struct ReviewCall<'a> {
    /// The model catalog entry and the provider's name of its model.
    pub entry: &'a str,
    pub model: &'a str,
    /// The provider's answer, whose own counts are taken when it has them.
    pub response: &'a serde_json::Value,
    /// Bytes sent, from which the input is estimated when the provider reports none.
    pub sent: usize,
}
