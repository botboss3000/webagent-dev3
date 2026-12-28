//! Who the outside agent's app is and where its sign-in may return to.
use crate::ClientFacts;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::{Host, Url};

/// Longest name shown, in characters.
const MAX_NAME: usize = 80;
/// Longest return address, in bytes.
const MAX_RETURN_ADDRESS: usize = 512;
/// Most return addresses of one app that registers itself. Google names one for each of its
/// environments (docs/outside-agents/access.md, 1.3).
const MAX_RETURN_ADDRESSES: usize = 20;
/// Bytes of all of them together: they travel sealed inside the client id, in a web address.
const MAX_RETURN_BYTES: usize = 3 * 1024;

/// An outside agent's app, from its published document or its own registration.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Client {
    pub client_id: String,
    pub name: String,
    /// Where its document is published; none when it only registered itself.
    pub document_host: Option<String>,
    pub return_addresses: Vec<String>,
}

impl Client {
    /// What the person is shown when the sign-in is to return to `address`; none when the app
    /// did not name that address.
    #[must_use]
    pub fn facts(&self, address: &str) -> Option<ClientFacts> {
        let url = return_address(address)?;
        self.return_addresses
            .iter()
            .any(|listed| same_return(listed, address, &url))
            .then_some(())?;
        let return_host = url.host_str()?.to_owned();
        Some(ClientFacts {
            client_id: self.client_id.clone(),
            name: self.name.clone(),
            host: self
                .document_host
                .clone()
                .unwrap_or_else(|| return_host.clone()),
            return_host,
            checked: self.document_host.is_some(),
        })
    }
}

/// What an app without a published document says about itself.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Registration {
    pub name: String,
    pub return_addresses: Vec<String>,
}

/// Why a registration is refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistrationFault {
    /// Not an object, or its name is not a text.
    Metadata,
    /// No list of return addresses.
    NoAddresses,
    /// More addresses than are taken, or longer ones: their number.
    TooManyAddresses(usize),
    /// None of this many addresses is one a browser can safely return to.
    NoUsableAddress(usize),
}

impl Registration {
    /// Addresses of a kind not accepted here are left out, as RFC 7591 allows; the answer names
    /// the ones that were taken.
    pub fn read(sent: &Value) -> Result<Self, RegistrationFault> {
        if !sent.is_object() {
            return Err(RegistrationFault::Metadata);
        }
        let listed = sent["redirect_uris"]
            .as_array()
            .filter(|listed| !listed.is_empty())
            .ok_or(RegistrationFault::NoAddresses)?;
        let return_addresses: Vec<String> = listed
            .iter()
            .filter_map(Value::as_str)
            .filter(|text| return_address(text).is_some())
            .map(str::to_owned)
            .collect();
        if return_addresses.is_empty() {
            return Err(RegistrationFault::NoUsableAddress(listed.len()));
        }
        let bytes: usize = return_addresses.iter().map(String::len).sum();
        if return_addresses.len() > MAX_RETURN_ADDRESSES || bytes > MAX_RETURN_BYTES {
            return Err(RegistrationFault::TooManyAddresses(listed.len()));
        }
        let name = match &sent["client_name"] {
            Value::Null => String::new(),
            Value::String(name) => shown_name(name),
            _ => return Err(RegistrationFault::Metadata),
        };
        Ok(Self {
            name: named_or_host(name, &return_addresses[0]),
            return_addresses,
        })
    }

    #[must_use]
    pub fn client(self, client_id: &str) -> Client {
        Client {
            client_id: client_id.to_owned(),
            name: self.name,
            document_host: None,
            return_addresses: self.return_addresses,
        }
    }
}

/// The address of an app's published document, when `client_id` is one: https on its normal
/// port, a host name and a path, written in the one form that needs no correction.
#[must_use]
pub fn document_address(client_id: &str) -> Option<Url> {
    let url = Url::parse(client_id).ok()?;
    let plain = url.scheme() == "https"
        && url.domain().is_some()
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.path() != "/";
    (plain && client_id.len() <= MAX_RETURN_ADDRESS && url.as_str() == client_id).then_some(url)
}

/// The app described by the document published at `address`; none when the document names
/// another app, needs a kind of proof this app does not offer, or lists no usable return
/// address. Return addresses of a kind not accepted here are left out.
#[must_use]
pub fn client_of_document(address: &Url, document: &Value) -> Option<Client> {
    if document["client_id"].as_str() != Some(address.as_str()) || !allows_no_secret(document) {
        return None;
    }
    let return_addresses: Vec<String> = document["redirect_uris"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .filter(|text| return_address(text).is_some())
        .map(str::to_owned)
        .collect();
    let host = address.host_str()?.to_owned();
    let name = shown_name(document["client_name"].as_str().unwrap_or_default());
    (!return_addresses.is_empty()).then(|| Client {
        client_id: address.to_string(),
        name: if name.is_empty() { host.clone() } else { name },
        document_host: Some(host),
        return_addresses,
    })
}

/// Where the document published at `address` says the app's picture is; none unless the document
/// names its own address and the picture has a plain https one.
#[must_use]
pub fn logo_of_document(address: &Url, document: &Value) -> Option<Url> {
    if document["client_id"].as_str() != Some(address.as_str()) {
        return None;
    }
    let text = document["logo_uri"].as_str()?;
    return_address(text).filter(|url| url.scheme() == "https" && url.port().is_none())
}

/// Whether the app may sign in without a secret of its own. ChatGPT prefers a signed proof and
/// names `none` only in its list of methods; an app that names no method is not held to one.
fn allows_no_secret(document: &Value) -> bool {
    let one = &document["token_endpoint_auth_method"];
    let list = &document["token_endpoint_auth_methods_supported"];
    one == "none"
        || list
            .as_array()
            .is_some_and(|methods| methods.iter().any(|method| method == "none"))
        || (one.is_null() && list.is_null())
}

/// `text` as a return address: https at a host name, or http on the person's own computer.
/// Browsers drop or replace some characters silently, so those are refused.
fn return_address(text: &str) -> Option<Url> {
    if text.len() > MAX_RETURN_ADDRESS
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_graphic() && byte != b'\\')
    {
        return None;
    }
    let url = Url::parse(text).ok()?;
    let place = match url.scheme() {
        "https" => url.domain().is_some(),
        "http" => own_computer(&url),
        _ => false,
    };
    (place && url.username().is_empty() && url.password().is_none() && url.fragment().is_none())
        .then_some(url)
}

fn own_computer(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(name)) => name == "localhost",
        Some(Host::Ipv4(address)) => address == std::net::Ipv4Addr::LOCALHOST,
        Some(Host::Ipv6(address)) => address == std::net::Ipv6Addr::LOCALHOST,
        None => false,
    }
}

/// Whether `sent` is the `listed` address: exactly, or on the person's own computer with any
/// port, because an app there takes a free one each time.
fn same_return(listed: &str, sent: &str, sent_url: &Url) -> bool {
    if listed == sent {
        return true;
    }
    if sent_url.scheme() != "http" {
        return false;
    }
    let without_port = |url: &Url| {
        let mut url = url.clone();
        url.set_port(None).ok().map(|()| url)
    };
    return_address(listed)
        .is_some_and(|url| url.scheme() == "http" && without_port(&url) == without_port(sent_url))
}

/// An app's claimed name as one short line, without characters that hide or reorder text.
pub(crate) fn shown_name(claimed: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'
                | '\u{e0000}'..='\u{e007f}')
    };
    let line: String = claimed
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !hidden(*c))
        .collect();
    let words: Vec<&str> = line.split(' ').filter(|word| !word.is_empty()).collect();
    let short: String = words.join(" ").chars().take(MAX_NAME).collect();
    short.trim_end().to_owned()
}

fn named_or_host(name: String, address: &str) -> String {
    if !name.is_empty() {
        return name;
    }
    return_address(address)
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DOCUMENT: &str = "https://client.example/oauth/client.json";

    fn registered(addresses: &[&str]) -> Client {
        Registration::read(&json!({"client_name":"Tool","redirect_uris":addresses}))
            .unwrap()
            .client("dcr.x")
    }

    #[test]
    fn a_sign_in_returns_only_to_an_address_the_app_named() {
        let client = registered(&["https://client.example/back", "http://127.0.0.1:5000/back"]);
        let facts = client.facts("https://client.example/back").unwrap();
        assert_eq!(facts.return_host, "client.example");
        assert_eq!(
            (facts.host.as_str(), facts.checked),
            ("client.example", false)
        );
        // On the person's own computer the port is free.
        for address in ["http://127.0.0.1:6123/back", "http://127.0.0.1/back"] {
            assert_eq!(client.facts(address).unwrap().return_host, "127.0.0.1");
        }
        for address in [
            "https://client.example/back/",
            "https://client.example/back?x=1",
            "https://client.example/back#x",
            "https://client.example:8443/back",
            "https://client.example.evil.example/back",
            "https://client.example@evil.example/back",
            "https://evil.example/back",
            "http://client.example/back",
            "https://client.example\\@evil.example/back",
            "http://127.0.0.1:6123/other",
            "http://localhost:5000/back",
            "https://127.0.0.1:5000/back",
            "",
        ] {
            assert_eq!(client.facts(address), None, "{address}");
        }
    }

    #[test]
    fn a_registration_names_usable_return_addresses() {
        for address in [
            "http://localhost/back",
            "http://[::1]:7000/back",
            "https://client.example/",
        ] {
            assert!(registered(&[address]).facts(address).is_some(), "{address}");
        }
        for address in [
            "app://back",
            "javascript:alert(1)",
            "http://client.example/back",
            "http://127.0.0.2/back",
            "http://localhost.evil.example/back",
            "https://203.0.113.5/back",
            "https://user@client.example/back",
            "https://client.example/back#",
            "https://client.example/ba\nck",
            "https://client.example/ back",
        ] {
            let sent = json!({"redirect_uris":[address]});
            assert_eq!(
                Registration::read(&sent),
                Err(RegistrationFault::NoUsableAddress(1)),
                "{address}"
            );
            // Beside a usable one it is left out, and nothing returns to it.
            let client = registered(&["https://client.example/ok", address]);
            assert_eq!(client.return_addresses, ["https://client.example/ok"]);
            assert_eq!(client.facts(address), None, "{address}");
        }
        let long = format!("https://client.example/{}", "a".repeat(MAX_RETURN_ADDRESS));
        let wide = format!("https://client.example/{}", "a".repeat(400));
        let (none, unusable) = (
            RegistrationFault::NoAddresses,
            RegistrationFault::NoUsableAddress(1),
        );
        for (sent, fault) in [
            (json!({}), none),
            (json!({"redirect_uris":[]}), none),
            (json!({"redirect_uris":"https://client.example/back"}), none),
            (json!({"redirect_uris":[7]}), unusable),
            (json!({"redirect_uris":[long]}), unusable),
            (
                json!({"redirect_uris":vec!["https://client.example/back"; 21]}),
                RegistrationFault::TooManyAddresses(21),
            ),
            (
                json!({"redirect_uris":vec![wide; 10]}),
                RegistrationFault::TooManyAddresses(10),
            ),
        ] {
            assert_eq!(Registration::read(&sent), Err(fault));
        }
        let named = json!({"client_name":7,"redirect_uris":["https://client.example/back"]});
        for sent in [json!([]), json!("x"), named] {
            assert_eq!(Registration::read(&sent), Err(RegistrationFault::Metadata));
        }
    }

    #[test]
    fn google_registers_all_its_environments_at_once() {
        let addresses: Vec<String> = ["r", "a"]
            .iter()
            .flat_map(|kind| {
                ["", "-sandbox", "-test"].map(|place| {
                    format!("https://oauth-redirect{place}.googleusercontent.com/{kind}/user_bound_custom-mcp-1")
                })
            })
            .collect();
        let listed: Vec<&str> = addresses.iter().map(String::as_str).collect();
        let client = registered(&listed);
        for address in listed {
            assert!(client.facts(address).is_some(), "{address}");
        }
    }

    #[test]
    fn a_claimed_name_is_one_short_plain_line() {
        assert_eq!(shown_name("  My\n\tTool  "), "My Tool");
        assert_eq!(shown_name("Clau\u{200b}de\u{202e}"), "Claude");
        assert_eq!(shown_name(&"é".repeat(200)).chars().count(), MAX_NAME);
        let unnamed = Registration::read(&json!({"client_name":"\u{200b}",
            "redirect_uris":["https://client.example/back"]}));
        assert_eq!(unnamed.unwrap().name, "client.example");
    }

    #[test]
    fn a_document_has_one_plain_https_address() {
        assert_eq!(document_address(DOCUMENT).unwrap().as_str(), DOCUMENT);
        for address in [
            "http://client.example/client.json",
            "https://client.example",
            "https://client.example/",
            "https://client.example:443/client.json",
            "https://client.example:8443/client.json",
            "https://user@client.example/client.json",
            "https://client.example/client.json#x",
            "https://client.example/a/../client.json",
            "https://client.example/%2e%2e/client.json",
            "https://CLIENT.example/client.json",
            "https://127.0.0.1/client.json",
            "https://[::1]/client.json",
            "dcr.abc",
            "",
        ] {
            assert_eq!(document_address(address), None, "{address}");
        }
    }

    #[test]
    fn a_document_speaks_only_for_its_own_address() {
        let address = document_address(DOCUMENT).unwrap();
        let read = |change: Value| {
            let mut document = json!({"client_id":DOCUMENT,"client_name":"Client",
                "token_endpoint_auth_method":"none",
                "redirect_uris":["https://client.example/back","app://back"]});
            for (key, value) in change.as_object().unwrap() {
                document[key] = value.clone();
            }
            client_of_document(&address, &document)
        };
        let client = read(json!({})).unwrap();
        assert_eq!(client.return_addresses, ["https://client.example/back"]);
        let facts = client.facts("https://client.example/back").unwrap();
        assert_eq!(
            (facts.host.as_str(), facts.checked),
            ("client.example", true)
        );
        // ChatGPT's form: another preferred method, `none` in the list.
        assert!(read(json!({"token_endpoint_auth_method":"private_key_jwt",
            "token_endpoint_auth_methods_supported":["private_key_jwt","none"]}))
        .is_some());
        assert!(read(json!({"token_endpoint_auth_method":null})).is_some());
        for change in [
            json!({"client_id":"https://client.example/other.json"}),
            json!({"client_id":null}),
            json!({"token_endpoint_auth_method":"client_secret_basic"}),
            json!({"token_endpoint_auth_method":"private_key_jwt",
                "token_endpoint_auth_methods_supported":["private_key_jwt"]}),
            json!({"redirect_uris":["app://back"]}),
            json!({"redirect_uris":null}),
        ] {
            assert_eq!(read(change.clone()), None, "{change}");
        }
        assert_eq!(client_of_document(&address, &json!([])), None);
    }

    #[test]
    fn a_document_names_the_picture_of_its_app() {
        let address = document_address(DOCUMENT).unwrap();
        let logo = |id: &str, logo: Value| {
            let document = json!({"client_id":id,"logo_uri":logo});
            logo_of_document(&address, &document).map(String::from)
        };
        let picture = "https://cdn.example/logo.png";
        assert_eq!(logo(DOCUMENT, json!(picture)).as_deref(), Some(picture));
        assert_eq!(
            logo("https://client.example/other.json", json!(picture)),
            None
        );
        for refused in [
            json!(null),
            json!("http://cdn.example/logo.png"),
            json!("http://localhost/logo.png"),
            json!("https://127.0.0.1/logo.png"),
            json!("https://cdn.example:8443/logo.png"),
            json!("https://user@cdn.example/logo.png"),
            json!("data:image/png;base64,AAAA"),
        ] {
            assert_eq!(logo(DOCUMENT, refused.clone()), None, "{refused}");
        }
    }
}
