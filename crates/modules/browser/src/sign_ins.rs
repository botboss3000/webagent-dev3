//! Sign-ins a person saves from the browser inside the app (docs/browser-sign-ins.md): what their
//! page may send, the sign-in steps and the record made of it. The record is the saved site
//! sign-in the server browser already opens, and the user name and password are vault entries,
//! so nothing here is a store of its own.
use crate::site_origin;
use serde_json::{json, Value};

/// What marks a vault entry as made by the person's Save. Only such an entry is replaced or
/// deleted together with its sign-in, and its password goes only into a password field.
pub const PURPOSE: &str = "sign_in";
/// The most cookies one saved sign-in keeps.
const MAX_COOKIES: usize = 150;
const MAX_TEXT: usize = 1000;
const MAX_SELECTOR: usize = 300;
const MAX_URL: usize = 2048;

/// The user name and password somebody signed in with, and the fields they typed them in.
#[derive(Debug)]
pub struct Login {
    pub url: String,
    pub user: Field,
    pub password: Field,
    /// The user name was asked for on a page of its own.
    pub two_pages: bool,
}

/// One filled field. Its value is never printed.
pub struct Field {
    pub selector: String,
    pub value: String,
}

impl std::fmt::Debug for Field {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Field")
            .field("selector", &self.selector)
            .finish_non_exhaustive()
    }
}

/// `value` when it is a text of 1 to `most` characters a keyboard can type: the server browser
/// reads the private-use characters as keys such as Enter.
fn typed(value: &Value, most: usize) -> Option<String> {
    let text = value.as_str()?;
    let plain = |c: char| !c.is_control() && !('\u{E000}'..='\u{F8FF}').contains(&c);
    (!text.is_empty() && text.chars().count() <= most && text.chars().all(plain))
        .then(|| text.to_owned())
}

fn field(value: &Value) -> Option<Field> {
    Some(Field {
        selector: typed(&value["selector"], MAX_SELECTOR)?,
        value: typed(&value["value"], MAX_TEXT)?,
    })
}

/// The website a request is about: exactly an https origin.
pub fn origin(value: &Value) -> Option<&str> {
    let origin = value.as_str()?;
    (site_origin(origin).as_deref() == Some(origin)).then_some(origin)
}

/// The login the page sent for `origin`, or `None` when it is not one.
pub fn login(value: &Value, origin: &str) -> Option<Login> {
    let url = typed(&value["url"], MAX_URL)?;
    if site_origin(&url).as_deref() != Some(origin) {
        return None;
    }
    Some(Login {
        url,
        user: field(&value["user"])?,
        password: field(&value["password"])?,
        two_pages: value["two_pages"] == true,
    })
}

/// The cookies the page sent, kept to the known fields and to those a visit to `origin` itself
/// uses; `None` when one is for another website, something is malformed or there is none.
pub fn cookies(value: &Value, origin: &str) -> Option<Vec<Value>> {
    let host = url::Url::parse(origin).ok()?.host_str()?.to_lowercase();
    let sent = value.as_array()?;
    if sent.is_empty() || sent.len() > MAX_COOKIES {
        return None;
    }
    sent.iter()
        .map(|cookie| own_cookie(cookie, &host))
        .collect()
}

fn own_cookie(cookie: &Value, host: &str) -> Option<Value> {
    let domain = cookie["domain"].as_str()?.to_lowercase();
    let its = domain.trim_start_matches('.');
    // One label alone is a whole top-level domain.
    let parent = its.contains('.') && host.ends_with(&format!(".{its}"));
    if its != host && !(parent && domain.starts_with('.')) {
        return None;
    }
    let mut kept = json!({
        "name": cookie["name"].as_str()?,
        "value": cookie["value"].as_str()?,
        "domain": domain,
        "path": cookie["path"].as_str().filter(|path| path.starts_with('/'))?,
        "httpOnly": cookie["httpOnly"] == true,
        "secure": cookie["secure"] == true,
    });
    if let Some(same) = cookie["sameSite"]
        .as_str()
        .filter(|same| ["Strict", "Lax", "None"].contains(same))
    {
        kept["sameSite"] = json!(same);
    }
    if let Some(expires) = cookie["expires"].as_f64().filter(|at| *at > 0.0) {
        kept["expires"] = json!(expires);
    }
    Some(kept)
}

/// New names for the vault entries of one sign-in, `[user name, password]`. They name the website,
/// since the person sees them, and end in something random: no other entry has them.
pub fn entry_names(origin: &str) -> [String; 2] {
    let host = origin.trim_start_matches("https://");
    let host: String = host
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .take(28)
        .collect();
    let some = uuid::Uuid::new_v4().simple().to_string();
    ["user", "password"].map(|what| format!("signin_{host}_{}_{what}", &some[..12]))
}

/// How the server browser signs in again. Made here and never sent by the page, so a page cannot
/// have anything else typed or pressed.
pub fn steps(login: &Login, [user, password]: &[String; 2]) -> Value {
    let fill = |field: &Field, vault: &str| json!({"action":"type","selector":field.selector,"vault":vault,"totp":false});
    let enter = |field: &Field| json!({"action":"press","selector":field.selector,"key":"Enter"});
    let mut steps = vec![fill(&login.user, user)];
    if login.two_pages {
        steps.push(enter(&login.user));
    }
    steps.push(fill(&login.password, password));
    steps.push(enter(&login.password));
    Value::Array(steps)
}

/// Whether the record holds how to sign in again, which a session without a password never takes away.
pub fn has_steps(record: &Value) -> bool {
    record["steps"].as_array().is_some_and(|it| !it.is_empty())
}

/// Whether the saved record can sign in by itself: then a session without a password is not needed.
pub fn signs_in(record: &Value) -> bool {
    record["status"] == "signed_in" && has_steps(record)
}

/// Names one save of a record, so that an answer to a card replaces only what the card spoke of.
/// Those saved by the server browser have no `version`.
pub fn edition(record: &Value) -> String {
    match record["version"].as_str() {
        Some(version) => version.to_owned(),
        None => record["saved_at"].to_string(),
    }
}

/// Whether the vault entry `entry` was made for the sign-in `site`.
pub fn made_for(entry: &Value, site: &str) -> bool {
    entry["purpose"] == PURPOSE && entry["site"] == site
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    const SHOP: &str = "https://www.shop.example";

    fn cookie(domain: &str) -> Value {
        json!({"name":"sid","value":"v","domain":domain,"path":"/","httpOnly":true,"secure":true})
    }

    #[test]
    fn only_cookies_of_the_website_itself_are_kept() {
        for domain in ["www.shop.example", ".www.shop.example", ".shop.example"] {
            assert!(
                cookies(&json!([cookie(domain)]), SHOP).is_some(),
                "{domain}"
            );
        }
        for domain in [
            "bank.example",
            ".bank.example",
            "shop.example",
            "op.example",
            ".example",
            "a.www.shop.example",
            "",
            ".",
        ] {
            let sent = json!([cookie("www.shop.example"), cookie(domain)]);
            assert!(cookies(&sent, SHOP).is_none(), "{domain}");
        }
        assert!(cookies(&json!([]), SHOP).is_none());
        let many = vec![cookie("www.shop.example"); MAX_COOKIES + 1];
        assert!(cookies(&Value::Array(many), SHOP).is_none());
        let mut odd = cookie("www.shop.example");
        odd["url"] = json!("https://bank.example");
        odd["sameSite"] = json!("other");
        odd["expires"] = json!(-1);
        assert_eq!(
            cookies(&json!([odd]), SHOP).unwrap(),
            [cookie("www.shop.example")]
        );
    }

    #[test]
    fn a_login_is_for_its_own_address_and_types_only_text() {
        let sent = |url: &str, user: &str| {
            json!({"url":url,"user":{"selector":"#u","value":user},
                "password":{"selector":"#p","value":"fixture"},"two_pages":false})
        };
        let good = login(&sent("https://www.shop.example/in", "ann"), SHOP).unwrap();
        assert!(!format!("{good:?}").contains("fixture"));
        for (url, user) in [
            ("https://shop.example/in", "ann"),
            ("http://www.shop.example/in", "ann"),
            ("https://ann@www.shop.example/in", "ann"),
            ("https://www.shop.example/in", ""),
            ("https://www.shop.example/in", "ann\u{E007}"),
            ("https://www.shop.example/in", "ann\n"),
        ] {
            assert!(login(&sent(url, user), SHOP).is_none(), "{url} {user:?}");
        }
        let names = entry_names(SHOP);
        assert!(names.iter().all(|name| name.len() <= 64));
        assert_ne!(names, entry_names(SHOP));
        let actions = |login: &Login| -> Vec<String> {
            let steps = steps(login, &names);
            let steps = steps.as_array().unwrap();
            steps
                .iter()
                .map(|step| step["action"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(actions(&good), ["type", "type", "press"]);
        let two = Login {
            two_pages: true,
            ..good
        };
        assert_eq!(actions(&two), ["type", "press", "type", "press"]);
    }

    #[test]
    fn an_origin_is_https_and_nothing_more() {
        assert_eq!(origin(&json!(SHOP)), Some(SHOP));
        for other in [
            "http://shop.example",
            "https://shop.example/",
            "https://a@shop.example",
            "shop.example",
            "",
        ] {
            assert_eq!(origin(&json!(other)), None, "{other}");
        }
    }
}
