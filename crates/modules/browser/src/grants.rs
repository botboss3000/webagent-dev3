//! Sites a person allowed for a while through `request_site`: where they are kept, in the
//! person's own store, and which still count. A staff member who joined somebody else's chat
//! leaves theirs in that chat's record, under their name (`by`).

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

/// A site allowed until `expires`, by somebody other than the record's owner when `by` names them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Grant {
    pub host: String,
    pub expires: u64,
    pub by: Option<String>,
}

/// The unexpired sites the record's owner allowed: `{"grants":[{"host","expires_at"}]}`.
#[must_use]
pub fn live(record: Option<Value>, at: u64) -> Vec<(String, u64)> {
    given(record, at)
        .into_iter()
        .filter(|grant| grant.by.is_none())
        .map(|grant| (grant.host, grant.expires))
        .collect()
}

/// Every unexpired grant in a record, whoever gave it. An older record's `hosts` (Allow once,
/// before expiries) count for their own conversation until it ends.
#[must_use]
pub fn given(record: Option<Value>, at: u64) -> Vec<Grant> {
    let record = record.unwrap_or_default();
    let mut found: Vec<Grant> = record["grants"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|grant| {
            // A name that is not text must not pass for the owner's own grant.
            let by = match &grant["by"] {
                Value::Null => None,
                by => Some(by.as_str()?.to_owned()),
            };
            Some(Grant {
                host: grant["host"].as_str()?.to_owned(),
                expires: grant["expires_at"].as_u64()?,
                by,
            })
        })
        .filter(|grant| grant.expires > at)
        .collect();
    for host in record["hosts"].as_array().into_iter().flatten() {
        if let Some(host) = host.as_str() {
            found.push(Grant {
                host: host.to_owned(),
                expires: u64::MAX,
                by: None,
            });
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::{given, live};
    use serde_json::json;

    #[test]
    fn grants_expire_and_older_hosts_still_count() {
        let record = json!({"grants":[{"host":"a.example","expires_at":2000},
            {"host":"b.example","expires_at":1000},{"host":"d.example","expires_at":2000,"by":"staff"},
            {"host":"e.example","expires_at":2000,"by":7}],"hosts":["c.example"]});
        let staff: Vec<_> = given(Some(record.clone()), 1500)
            .into_iter()
            .filter_map(|grant| Some((grant.host, grant.by?)))
            .collect();
        assert_eq!(staff, [("d.example".to_owned(), "staff".to_owned())]);
        let hosts: Vec<String> = live(Some(record), 1500)
            .into_iter()
            .map(|(host, _)| host)
            .collect();
        assert_eq!(hosts, ["a.example", "c.example"]);
        assert!(live(None, 0).is_empty());
    }
}
