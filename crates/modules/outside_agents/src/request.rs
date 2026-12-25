//! The sign-in request an outside agent's app puts into the person's browser (RFC 6749, 7636,
//! 8707, 9207). What names the app, the way back or the agent is never answered by a redirect:
//! until all three are checked, the address to return to is only a claim.
use crate::address::{resource_address, resource_of_address};
use crate::Way;
use url::Url;

/// Longest query read, in bytes.
const MAX_QUERY: usize = 8 * 1024;
/// Longest `state` given back, in bytes.
const MAX_STATE: usize = 2 * 1024;
/// A SHA-256 digest in base64url without padding.
const CHALLENGE: usize = 43;

/// A readable request. The app and its way back are still to be checked.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Asked {
    pub client_id: String,
    pub redirect_uri: String,
    pub agent_id: String,
    pub way: Way,
    /// The address of that agent and way, in its one form.
    pub resource: String,
    pub state: Option<String>,
    /// What the app sent wrong, answered at its own address once that is checked.
    pub code_challenge: Result<String, Fault>,
}

/// A request that is shown as wrong and leads nowhere.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Unreadable {
    Query,
    Client,
    ReturnAddress,
    Resource,
}

/// The error codes given back to the app itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Fault {
    InvalidRequest,
    UnsupportedResponseType,
}

impl Fault {
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidRequest => "invalid_request",
            Self::UnsupportedResponseType => "unsupported_response_type",
        }
    }
}

impl Asked {
    /// `query` is the raw query of the page, `origin` this app's own public address.
    pub fn read(query: &str, origin: &str) -> Result<Self, Unreadable> {
        let query = query.strip_prefix('?').unwrap_or(query);
        if query.len() > MAX_QUERY {
            return Err(Unreadable::Query);
        }
        let mut fields = std::collections::HashMap::new();
        for (name, value) in url::form_urlencoded::parse(query.as_bytes()) {
            // Sent twice, two readers could each pick another one.
            if fields
                .insert(name.into_owned(), value.into_owned())
                .is_some()
            {
                return Err(Unreadable::Query);
            }
        }
        let mut take = |name: &str| fields.remove(name).filter(|value| !value.is_empty());
        let client_id = take("client_id").ok_or(Unreadable::Client)?;
        let redirect_uri = take("redirect_uri").ok_or(Unreadable::ReturnAddress)?;
        let resource = take("resource").ok_or(Unreadable::Resource)?;
        let (agent_id, way) = resource_of_address(origin, &resource).ok_or(Unreadable::Resource)?;
        let state = take("state");
        if state.as_ref().is_some_and(|state| state.len() > MAX_STATE) {
            return Err(Unreadable::Query);
        }
        let kind = take("response_type");
        let method = take("code_challenge_method");
        let challenge = take("code_challenge").filter(|sent| {
            sent.len() == CHALLENGE
                && sent
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        });
        let code_challenge = match (kind.as_deref(), method.as_deref(), challenge) {
            (Some("code"), Some("S256"), Some(challenge)) => Ok(challenge),
            (Some("code") | None, _, _) => Err(Fault::InvalidRequest),
            (Some(_), _, _) => Err(Fault::UnsupportedResponseType),
        };
        Ok(Self {
            client_id,
            redirect_uri,
            way,
            resource: resource_address(origin, &agent_id, way),
            agent_id,
            state,
            code_challenge,
        })
    }
}

/// The checked return address with the answer added: `code` or `error`, the app's own `state`,
/// and this app's address, by which the app knows who answers.
#[must_use]
pub fn answer_address(
    redirect_uri: &str,
    answer: (&str, &str),
    state: Option<&str>,
    origin: &str,
) -> Option<String> {
    let mut url = Url::parse(redirect_uri).ok()?;
    {
        let mut query = url.query_pairs_mut();
        query.append_pair(answer.0, answer.1);
        if let Some(state) = state {
            query.append_pair("state", state);
        }
        query.append_pair("iss", origin);
    }
    Some(url.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: &str = "https://app.example";

    fn query(change: &[(&str, &str)]) -> String {
        let challenge = "a".repeat(CHALLENGE);
        let mut fields = vec![
            ("response_type", "code"),
            ("client_id", "dcr.x"),
            ("redirect_uri", "https://client.example/back"),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("resource", "https://app.example/a/helper/mcp"),
            ("state", "a b&c"),
        ];
        for (name, value) in change {
            fields.retain(|(known, _)| known != name);
            fields.push((name, value));
        }
        url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(fields)
            .finish()
    }

    #[test]
    fn a_request_names_one_agent_and_one_way() {
        let loud = [("resource", "HTTPS://APP.example/a/helper/mcp")];
        let asked = Asked::read(&query(&loud), ORIGIN).unwrap();
        assert_eq!(asked.resource, "https://app.example/a/helper/mcp");
        let asked = Asked::read(&format!("?{}", query(&[])), ORIGIN).unwrap();
        assert_eq!(
            (asked.agent_id.as_str(), asked.way),
            ("helper", Way::McpAgent)
        );
        assert_eq!(asked.state.as_deref(), Some("a b&c"));
        assert!(asked.code_challenge.is_ok());
        // Unknown fields are left alone.
        assert!(Asked::read(&query(&[("scope", "agent more"), ("x", "y")]), ORIGIN).is_ok());
    }

    #[test]
    fn what_cannot_be_checked_is_never_sent_back() {
        let long = "s".repeat(MAX_STATE + 1);
        for (change, expected) in [
            (("client_id", ""), Unreadable::Client),
            (("redirect_uri", ""), Unreadable::ReturnAddress),
            (("resource", ""), Unreadable::Resource),
            (
                ("resource", "https://other.example/a/helper/mcp"),
                Unreadable::Resource,
            ),
            (
                ("resource", "https://app.example/a/helper/mcp?x"),
                Unreadable::Resource,
            ),
            (
                ("resource", "https://app.example/a/helper/other"),
                Unreadable::Resource,
            ),
            (("state", long.as_str()), Unreadable::Query),
        ] {
            assert_eq!(
                Asked::read(&query(&[change]), ORIGIN),
                Err(expected),
                "{change:?}"
            );
        }
        let twice = format!("{}&client_id=dcr.y", query(&[]));
        assert_eq!(Asked::read(&twice, ORIGIN), Err(Unreadable::Query));
        let huge = format!("{}&x={}", query(&[]), "y".repeat(MAX_QUERY));
        assert_eq!(Asked::read(&huge, ORIGIN), Err(Unreadable::Query));
    }

    #[test]
    fn a_request_without_a_proof_of_the_app_is_answered_at_its_address() {
        for (change, expected) in [
            (("response_type", "token"), Fault::UnsupportedResponseType),
            (("response_type", ""), Fault::InvalidRequest),
            (("code_challenge", ""), Fault::InvalidRequest),
            (("code_challenge", "short"), Fault::InvalidRequest),
            (("code_challenge_method", "plain"), Fault::InvalidRequest),
            (("code_challenge_method", ""), Fault::InvalidRequest),
        ] {
            let asked = Asked::read(&query(&[change]), ORIGIN).unwrap();
            assert_eq!(asked.code_challenge, Err(expected), "{change:?}");
        }
    }

    #[test]
    fn an_answer_keeps_the_apps_own_query_and_says_who_answers() {
        let to = |address, state| answer_address(address, ("code", "a&b"), state, ORIGIN).unwrap();
        assert_eq!(
            to("https://client.example/back?x=1", Some("s t")),
            "https://client.example/back?x=1&code=a%26b&state=s+t&iss=https%3A%2F%2Fapp.example"
        );
        assert_eq!(
            to("http://127.0.0.1:6123/back", None),
            "http://127.0.0.1:6123/back?code=a%26b&iss=https%3A%2F%2Fapp.example"
        );
    }
}
