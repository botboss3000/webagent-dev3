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

/// The browser a sign-in was saved in, as the record's `saved_by` keeps it.
#[derive(Clone, Copy, Debug)]
pub enum SavedBy<'a> {
    /// The browser inside the app.
    App,
    /// A linked browser, with the name it had then; empty when it is not known.
    Linked { device: &'a str, name: &'a str },
    /// The server browser, when an agent saved it with the person's approval.
    Server,
}

impl SavedBy<'_> {
    #[must_use]
    pub fn record(self) -> Value {
        match self {
            Self::App => json!({"kind":"app"}),
            Self::Linked { device, name } => json!({"kind":"linked","device":device,"name":name}),
            Self::Server => json!({"kind":"server"}),
        }
    }
}

/// Where the way to sign in came from that a save without a login leaves as it was: `before` is the
/// record it had. Somebody else may have typed that login.
#[must_use]
pub fn login_by(before: &Value) -> Value {
    [&before["login_by"], &before["saved_by"]]
        .into_iter()
        .find(|by| by.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}))
}

/// The browser `record` was saved in, in words, and that of an earlier login it still uses; `None`
/// for one saved before this was kept.
#[must_use]
pub fn saved_in(record: &Value) -> Option<String> {
    let browser = words(&record["saved_by"])?;
    let login = &record["login_by"];
    if !login.is_object() {
        return Some(browser);
    }
    let from = words(login).map_or_else(String::new, |by| format!(" from {by}"));
    Some(format!("{browser}, with the login saved earlier{from}"))
}

fn words(by: &Value) -> Option<String> {
    Some(match by["kind"].as_str()? {
        "app" => "the browser inside the app".to_owned(),
        "server" => "the server browser, by an agent".to_owned(),
        "linked" => match plain_name(by["name"].as_str().unwrap_or_default()) {
            name if name.is_empty() => "a linked browser".to_owned(),
            name => format!("your linked browser \u{201c}{name}\u{201d}"),
        },
        _ => return None,
    })
}

/// A browser's name without what could make the words around it read differently: quotes, line
/// breaks and characters that are not seen or turn the reading direction.
fn plain_name(name: &str) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(
                c,
                '"' | '\u{201c}'..='\u{201f}' | '\u{ad}' | '\u{61c}' | '\u{feff}'
            )
            || matches!(c, '\u{180e}' | '\u{e0000}'..='\u{e007f}')
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
    };
    let name: String = name.chars().filter(|c| !hidden(*c)).take(80).collect();
    name.trim().to_owned()
}

/// What the person is told about the save of `record`: the website and the browser, never what was
/// typed. `replaced`: there was one for this website before.
#[must_use]
pub fn saved_notice(record: &Value, replaced: bool) -> String {
    let website = record["origin"].as_str().unwrap_or_default();
    let browser = saved_in(record).unwrap_or_else(|| "a browser".to_owned());
    let done = if replaced { "replaced" } else { "saved" };
    let unlink = if from_linked(record) {
        " and unlink that browser under Linked Browsers"
    } else {
        ""
    };
    format!(
        "The sign-in for {website} was {done} from {browser}. If this wasn't you, open Manage \
         account, remove it under Signed-in Sites{unlink}."
    )
}

/// Said too when the person had not read about the save before this one from the same browser.
pub const SAVED_BEFORE: &str =
    " There was an earlier save from that browser that you had not read about.";

/// Whether `record` was saved in a linked browser, or still uses a login from one: somebody else
/// may have got hold of it.
#[must_use]
pub fn from_linked(record: &Value) -> bool {
    ["saved_by", "login_by"]
        .iter()
        .any(|by| record[*by]["kind"] == "linked")
}

/// Names what is told about a website and a browser: the next save there takes the place of the
/// word before, so that many saves can't push other notifications out.
#[must_use]
pub fn notice_reference(record: &Value) -> String {
    let part = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let by = &record["saved_by"];
    let (id, kind, device) = (part(&record["id"]), part(&by["kind"]), part(&by["device"]));
    format!("site_sign_in:{id}:{kind}:{device}")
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

    #[test]
    fn a_save_says_which_browser_made_it_and_old_ones_say_nothing() {
        let of = |by: SavedBy<'_>| json!({"origin":SHOP,"saved_by":by.record()});
        let linked = |name| SavedBy::Linked { device: "d1", name };
        assert_eq!(saved_in(&json!({"origin":SHOP})), None);
        assert_eq!(
            saved_in(&of(SavedBy::App)).unwrap(),
            "the browser inside the app"
        );
        assert_eq!(saved_in(&of(linked(""))).unwrap(), "a linked browser");
        // A name can't end its quotes, start a line or turn the words round.
        let named = of(linked("Work\u{201d}\n laptop\u{202e}"));
        assert_eq!(
            saved_in(&named).unwrap(),
            "your linked browser \u{201c}Work laptop\u{201d}"
        );
        let told = saved_notice(&named, true);
        assert!(told.contains(SHOP) && told.contains("replaced") && told.contains("unlink"));
        let told = saved_notice(&of(SavedBy::Server), false);
        assert!(
            told.contains("was saved") && !told.contains("unlink"),
            "{told}"
        );
    }

    /// A session saved later never stands for the login that somebody else may have typed.
    #[test]
    fn an_earlier_login_keeps_its_own_browser() {
        let stolen = SavedBy::Linked {
            device: "d1",
            name: "Old phone",
        };
        let first = json!({"saved_by":stolen.record()});
        let second = json!({"saved_by":SavedBy::App.record(),"login_by":login_by(&first)});
        let said = "the browser inside the app, with the login saved earlier";
        let whole = format!("{said} from your linked browser \u{201c}Old phone\u{201d}");
        assert_eq!(saved_in(&second).unwrap(), whole);
        assert_eq!(login_by(&second), first["saved_by"]);
        // One of an unknown browser says so much.
        let old = json!({"saved_by":SavedBy::App.record(),"login_by":login_by(&json!({}))});
        assert_eq!(saved_in(&old).unwrap(), said);
    }
}
