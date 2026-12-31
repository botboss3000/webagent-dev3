//! Sites a person allowed for a while through `request_site`: where they are kept, in the
//! person's own store, and which still count.

use serde_json::Value;

/// `{grants: [{host, expires_at}]}`: the sites allowed for conversation `sid`.
#[must_use]
pub fn chat_key(sid: &str) -> String {
    format!("administrator_browser:site_once:{sid}")
}

/// The sites allowed for all the person's conversations with `agent`, until each expires.
#[must_use]
pub fn agent_key(agent: &str) -> String {
    format!("administrator_browser:site_grants:{agent}")
}

/// Unexpired grants in a record: `{"grants":[{"host","expires_at"}]}`. An older record's
/// `hosts` (Allow once, before expiries) count for their own conversation until it ends.
#[must_use]
pub fn live(record: Option<Value>, at: u64) -> Vec<(String, u64)> {
    let record = record.unwrap_or_default();
    let mut found: Vec<(String, u64)> = record["grants"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|grant| {
            Some((
                grant["host"].as_str()?.to_owned(),
                grant["expires_at"].as_u64()?,
            ))
        })
        .filter(|(_, expires)| *expires > at)
        .collect();
    for host in record["hosts"].as_array().into_iter().flatten() {
        if let Some(host) = host.as_str() {
            found.push((host.to_owned(), u64::MAX));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::live;
    use serde_json::json;

    #[test]
    fn grants_expire_and_older_hosts_still_count() {
        let record = json!({"grants":[{"host":"a.example","expires_at":2000},
            {"host":"b.example","expires_at":1000}],"hosts":["c.example"]});
        let hosts: Vec<String> = live(Some(record), 1500)
            .into_iter()
            .map(|(host, _)| host)
            .collect();
        assert_eq!(hosts, ["a.example", "c.example"]);
        assert!(live(None, 0).is_empty());
    }
}
