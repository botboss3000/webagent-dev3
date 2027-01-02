//! Account mail: the durable outbox ([`outbox`]), its live settings ([`settings`]) and the
//! SMTP submission client that delivers it ([`smtp`]).
//!
//! Mail is queued inside the request's own write transaction and sent later by one sender
//! task in the API process, so an answer never waits on (or reveals) a send. The sender reads
//! the SMTP password from [`PASSWORD_FILE`], a file the user creates and mounts into the API
//! container only; without it mail stays queued and the rest of the app works as before.
pub mod outbox;
pub mod settings;
pub mod smtp;
#[cfg(test)]
mod tests;

pub use settings::{Limits, Settings, Tls};

use std::time::Duration;
use tokio::sync::Notify;
use webagent_configuration::brand;

/// The SMTP password inside the API container (mounted read-only from
/// `/etc/webagent/<instance>/mail/`). Fixed here, never a setting, so no configuration value
/// can point the sender at another secret.
pub const PASSWORD_FILE: &str = "/run/webagent/mail/smtp-password";

/// The one answer of every mail feature on a server without mail settings.
pub const NOT_SET_UP: &str = "Mail is not set up on this server";

static WAKE: Notify = Notify::const_new();

/// Hint that a mail was queued: the sender looks at the outbox now instead of at its next
/// planned time. The outbox rows stay the authority; a lost hint only delays a send.
pub fn wake() {
    WAKE.notify_one();
}

/// Wait for a [`wake`] hint or `timeout`, whichever comes first.
pub async fn wait(timeout: Duration) {
    let _ = tokio::time::timeout(timeout, WAKE.notified()).await;
}

/// Whether `address` is one plain email address: at most 254 bytes of printable ASCII,
/// exactly one `@`, a dotted domain, and nothing that could end or extend a mail header.
#[must_use]
pub fn valid_address(address: &str) -> bool {
    let Some((local, domain)) = address.split_once('@') else {
        return false;
    };
    let local_ok = !local.is_empty()
        && local.len() <= 64
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && local
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"!#$%&'*+-/=?^_`{|}~.".contains(&byte));
    let domain_ok = domain.contains('.')
        && domain.len() <= 253
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        });
    address.len() <= 254 && local_ok && domain_ok
}

/// One account mail as the sender delivers it; only fixed template text and the link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub to: String,
    pub subject: String,
    pub body: String,
}

impl Message {
    /// The sealed part of an outbox row.
    #[must_use]
    pub fn to_value(&self) -> serde_json::Value {
        serde_json::json!({"to": self.to, "subject": self.subject, "body": self.body})
    }

    /// The message from an unsealed outbox row; `None` for a malformed one.
    #[must_use]
    pub fn from_value(value: &serde_json::Value) -> Option<Self> {
        let text = |key: &str| value[key].as_str().map(str::to_owned);
        Some(Self {
            to: text("to").filter(|to| valid_address(to))?,
            subject: text("subject")?,
            body: text("body")?,
        })
    }
}

/// The administrator's test mail: fixed text, nothing from any account.
#[must_use]
pub fn test_message(to: &str) -> Message {
    let app = brand::name();
    Message {
        to: to.to_owned(),
        subject: format!("{app} test mail"),
        body: format!(
            "This is a test mail from {app}. Mail sending works on this server.\n\n\
             If you did not ask for it, you can ignore this mail.\n"
        ),
    }
}

/// The verification mail: fixed text and the link; nothing typed by anyone but the address.
#[must_use]
pub fn verify_message(to: &str, link: &str) -> Message {
    let app = brand::name();
    Message {
        to: to.to_owned(),
        subject: format!("Confirm your email address for {app}"),
        body: format!(
            "Someone asked to use this email address for a {app} account.\n\n\
             To confirm it, open this link within 24 hours, while you stay signed in where \
             you asked for it:\n{link}\n\n\
             If this was not you, ignore this mail. Nothing changes until the link is opened.\n"
        ),
    }
}

/// Sent instead of a link when the address already belongs to another account.
#[must_use]
pub fn address_in_use_message(to: &str) -> Message {
    let app = brand::name();
    Message {
        to: to.to_owned(),
        subject: format!("Your email address was entered on {app}"),
        body: format!(
            "Someone asked to use this email address for a {app} account, but it already \
             belongs to an account. Nothing was changed.\n\n\
             If this was not you, ignore this mail.\n"
        ),
    }
}

/// Sent to the old address after the account's address changed.
#[must_use]
pub fn address_changed_message(to: &str) -> Message {
    let app = brand::name();
    Message {
        to: to.to_owned(),
        subject: format!("The email address on your {app} account was changed"),
        body: format!(
            "The email address on your {app} account was changed to another address. \
             Mail about the account now goes there.\n\n\
             If you did not do this, sign in and change your password, or ask the \
             administrator for help.\n"
        ),
    }
}

/// Which account a reset mail is about.
#[derive(Clone, Copy, Debug)]
pub enum ResetAccount<'a> {
    /// One of the app's own.
    App,
    /// One of a client's: the person knows the agent they asked at, by this name.
    Agent(Option<&'a str>),
}

/// An agent's name for a mail. Its owner typed it, so only letters, digits, spaces, hyphens and
/// apostrophes stay: nothing a mail program turns into a link. `None` when nothing is left.
fn plain_name(name: &str) -> Option<String> {
    let kept: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '\'') {
                c
            } else {
                ' '
            }
        })
        .collect();
    let words: Vec<&str> = kept.split_whitespace().collect();
    let short: String = words.join(" ").chars().take(60).collect();
    let short = short.trim();
    (!short.is_empty()).then(|| short.to_owned())
}

/// The password reset mail: fixed text, the link and, for a client's account, the agent's name
/// ([`plain_name`]); otherwise nothing typed by anyone but the address.
#[must_use]
pub fn reset_message(to: &str, link: &str, account: ResetAccount<'_>) -> Message {
    let agent = match account {
        ResetAccount::Agent(name) => name.and_then(plain_name),
        ResetAccount::App => None,
    };
    let (subject, whose) = match (account, agent) {
        (ResetAccount::App, _) => {
            let app = brand::name();
            (
                format!("Reset your {app} password"),
                format!("the {app} account"),
            )
        }
        (ResetAccount::Agent(_), Some(agent)) => (
            format!("Reset your password for {agent}"),
            format!("the account for {agent}"),
        ),
        (ResetAccount::Agent(_), None) => {
            ("Reset your password".to_owned(), "the account".to_owned())
        }
    };
    Message {
        to: to.to_owned(),
        subject,
        body: format!(
            "Someone asked to reset the password of {whose} that uses this email \
             address.\n\nTo choose a new password, open this link within 30 minutes:\n{link}\n\n\
             If this was not you, ignore this mail. Your password stays as it is.\n"
        ),
    }
}

/// Sent to the verified address after the account's password changed.
#[must_use]
pub fn password_changed_message(to: &str) -> Message {
    let app = brand::name();
    Message {
        to: to.to_owned(),
        subject: format!("Your {app} password was changed"),
        body: format!(
            "The password of your {app} account was changed, and every sign-in of the \
             account was ended.\n\nIf you did not do this, reset your password from the \
             sign-in page right away, or ask the administrator for help.\n"
        ),
    }
}

/// Sent to the verified address after a recovery code was used to sign in.
#[must_use]
pub fn recovery_code_used_message(to: &str, left: usize) -> Message {
    let app = brand::name();
    Message {
        to: to.to_owned(),
        subject: format!("A {app} recovery code was used"),
        body: format!(
            "A recovery code was used to sign in to your {app} account. {left} unused codes \
             are left.\n\nIf this was not you, sign in, change your password and make new \
             recovery codes, or ask the administrator for help.\n"
        ),
    }
}

/// Sent to the verified address when notifications were turned on for a new device, so a
/// stolen sign-in cannot hide it (the Notifications page entry can be marked read).
#[must_use]
pub fn push_device_added_message(to: &str, device: &str) -> Message {
    let app = brand::name();
    Message {
        to: to.to_owned(),
        subject: "Notifications were turned on for a new device".into(),
        body: format!(
            "Notifications from your {app} chats were turned on for {device}. They show the \
             chat title and the first line of a message.\n\nIf this was not you, sign in, \
             remove the device under Manage account, Notifications on your devices, and \
             change your password.\n"
        ),
    }
}

/// Sent to the verified address after a change to how the account signs in. `what` is one
/// of the fixed sentences the accounts module passes, with `{app}` for the product's name (for
/// example "A passkey was added to your {app} account."); never text an account typed.
#[must_use]
pub fn sign_in_changed_message(to: &str, what: &'static str) -> Message {
    let app = brand::name();
    Message {
        to: to.to_owned(),
        subject: format!("How your {app} account signs in was changed"),
        body: format!(
            "{}\n\nIf this was not you, reset your password from the sign-in page with this \
             address right away: the reset page shows the passkeys and the authenticator app \
             added in the last 30 days and lets you remove them. For older ones, or if you \
             cannot reset, ask the administrator for help.\n",
            what.replace("{app}", &app)
        ),
    }
}

/// Sent to the verified address when the person, or somebody in their name, connected an outside
/// agent (docs/outside-agents.md).
#[must_use]
pub fn outside_agent_connected_message(to: &str) -> Message {
    let app = brand::name();
    Message {
        to: to.to_owned(),
        subject: format!("An outside agent was connected to your {app} account"),
        body: format!(
            "An outside agent was connected to your {app} account, or got a token for it. It can \
             use one of your agents as you. You can see until when, and cancel it any time, in \
             {app} under Manage account, Connected agents.\n\nIf this was not you, change or reset your \
             password; that ends the connection.\n"
        ),
    }
}

/// Sent to an address that was removed from an account (the warning goes out before the
/// address is cleared).
#[must_use]
pub fn address_removed_message(to: &str) -> Message {
    let app = brand::name();
    Message {
        to: to.to_owned(),
        subject: format!("Your email address was removed from your {app} account"),
        body: format!(
            "This email address was removed from your {app} account. From now on the \
             account gets no mail, and a password reset cannot reach it.\n\nIf you did not \
             do this, ask the administrator for help right away.\n"
        ),
    }
}
