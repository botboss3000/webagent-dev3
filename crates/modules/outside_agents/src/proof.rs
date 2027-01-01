//! Proof and identity of the outside agent's app during sign-in.
use crate::ClientFacts;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use sha2::{Digest, Sha256};
use url::Url;

/// Whether `verifier` is the secret behind the S256 `challenge` of the sign-in request
/// (RFC 7636), so a code read on its way is useless to anybody else.
#[must_use]
pub fn pkce_matches(verifier: &str, challenge: &str) -> bool {
    let allowed = |byte: u8| byte.is_ascii_alphanumeric() || b"-._~".contains(&byte);
    (43..=128).contains(&verifier.len())
        && verifier.bytes().all(allowed)
        && URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) == challenge
}

/// Whether both name the same address; only scheme and host ignore letter case.
#[must_use]
pub fn same_resource(one: &str, other: &str) -> bool {
    one == other
        || matches!((Url::parse(one), Url::parse(other)), (Ok(one), Ok(other)) if one == other)
}

/// What makes two connections come from the same app: the address of its published document,
/// or for an app without one its claimed name and return address. The port is left out,
/// because an app on the person's computer takes a new one each time.
#[must_use]
pub fn client_key(client: &ClientFacts, redirect_uri: &str) -> Vec<u8> {
    let text = if client.checked {
        serde_json::json!(["document", client.client_id])
    } else {
        let address = Url::parse(redirect_uri).map_or_else(
            |_| redirect_uri.to_owned(),
            |mut url| {
                // Fails only for addresses that have no port to remove.
                let _ = url.set_port(None);
                url.into()
            },
        );
        serde_json::json!(["claimed", client.name, address])
    };
    Sha256::digest(text.to_string().as_bytes()).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    // The example of RFC 7636 appendix B.
    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const CHALLENGE: &str = "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM";

    #[test]
    fn only_the_right_verifier_proves_the_request() {
        assert!(pkce_matches(VERIFIER, CHALLENGE));
        assert!(!pkce_matches(&VERIFIER.replace('d', "e"), CHALLENGE));
        // The "plain" method: the challenge itself is not a proof.
        assert!(!pkce_matches(CHALLENGE, CHALLENGE));
        assert!(!pkce_matches("", CHALLENGE));
        assert!(!pkce_matches(&"a".repeat(129), CHALLENGE));
        assert!(!pkce_matches(&format!("{} ", &VERIFIER[..42]), CHALLENGE));
    }

    #[test]
    fn a_resource_is_one_agent_and_one_way() {
        let address = "https://app.example/agent/helper/mcp";
        assert!(same_resource(address, address));
        assert!(same_resource(
            "HTTPS://APP.example/agent/helper/mcp",
            address
        ));
        for other in [
            "https://app.example/agent/helper/mcp-tools",
            "https://app.example/agent/Helper/mcp",
            "https://app.example/agent/helper/mcp/",
            "https://app.example/agent/helper/mcp?x=1",
            "http://app.example/agent/helper/mcp",
            "https://other.example/agent/helper/mcp",
            "",
        ] {
            assert!(!same_resource(other, address), "{other}");
        }
    }

    #[test]
    fn an_app_is_known_again_without_its_port() {
        let client = |name: &str, checked| ClientFacts {
            client_id: "https://app.example/client.json".into(),
            name: name.into(),
            host: "app.example".into(),
            return_host: "127.0.0.1".into(),
            checked,
        };
        let one = "http://127.0.0.1:5001/callback";
        let two = "http://127.0.0.1:6002/callback";
        let claimed = client("Tool", false);
        assert_eq!(client_key(&claimed, one), client_key(&claimed, two));
        assert_ne!(
            client_key(&claimed, one),
            client_key(&claimed, "http://127.0.0.1:5001/other")
        );
        assert_ne!(
            client_key(&claimed, one),
            client_key(&client("Other", false), one)
        );
        // A published document is the identity; a claim never equals it.
        let checked = client("Tool", true);
        assert_eq!(
            client_key(&checked, one),
            client_key(&client("Renamed", true), "https://app.example/back")
        );
        assert_ne!(client_key(&checked, one), client_key(&claimed, one));
    }
}
