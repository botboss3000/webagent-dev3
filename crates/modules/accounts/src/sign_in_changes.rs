//! Warnings after a change to how an account signs in or is reached: a mail queued inside the
//! change's own transaction, and an entry on the account's Notifications page written after
//! it commits. Every text here is fixed; nothing an account typed goes into a warning.
use serde_json::Value;
use webagent_notifications::mail::{self, outbox, Message, Settings};

use crate::api::Host;
use crate::{RecordCodec, Repository};

/// One kind of change the owner is warned about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    PasskeyAdded,
    PasskeyRemoved,
    AuthenticatorOn,
    AuthenticatorOff,
    RecoveryCodesReplaced,
    /// An administrator removed every passkey and the authenticator.
    RemovedByAdministrator,
    /// A password reset removed recently added passkeys or the authenticator.
    RemovedByReset,
    UsernameChanged,
    /// The first confirmed address was added (no mail: the address itself just confirmed it).
    AddressAdded,
    /// The confirmed address was replaced (the old address gets `address_changed`).
    AddressChanged,
    /// The confirmed address was removed (the old address gets `address_changed`).
    AddressRemoved,
    /// An outside agent was connected to the account (docs/outside-agents.md). Its mail has a
    /// text of its own: how the account signs in did not change.
    OutsideAgentConnected,
    /// Ten wrong passwords or codes were typed in one sign-in at "Confirm it is you" or a
    /// password field (no mail: the entry is the record).
    TooManyWrongTries,
}

impl Change {
    /// The fixed first sentence of the `sign_in_changed` mail, `{app}` standing for the product's name; `None` for changes that send no
    /// such mail.
    #[must_use]
    pub fn mail_sentence(self) -> Option<&'static str> {
        Some(match self {
            Self::PasskeyAdded => "A passkey was added to your {app} account.",
            Self::PasskeyRemoved => "A passkey was removed from your {app} account.",
            Self::AuthenticatorOn => {
                "An authenticator app was turned on for your {app} account. Signing in now \
                 also asks for its code."
            }
            Self::AuthenticatorOff => "The authenticator app of your {app} account was turned off.",
            Self::RecoveryCodesReplaced => {
                "New recovery codes were made for your {app} account; the old ones no longer \
                 work."
            }
            Self::RemovedByAdministrator => {
                "The administrator removed the passkeys and the authenticator app of your \
                 {app} account."
            }
            Self::RemovedByReset => {
                "A password reset removed passkeys or the authenticator app from your {app} \
                 account."
            }
            Self::UsernameChanged => {
                "The username of your {app} account was changed. Sign in with the new \
                 username from now on."
            }
            Self::AddressAdded
            | Self::AddressChanged
            | Self::AddressRemoved
            | Self::OutsideAgentConnected
            | Self::TooManyWrongTries => return None,
        })
    }

    /// The Notifications page entry.
    #[must_use]
    pub fn notice(self) -> &'static str {
        match self {
            Self::PasskeyAdded => {
                "A passkey was added to your account. If this was not you, remove it under \
                 Manage account, Passkeys, and change your password."
            }
            Self::PasskeyRemoved => {
                "A passkey was removed from your account. If this was not you, change your \
                 password and check your passkeys under Manage account."
            }
            Self::AuthenticatorOn => {
                "An authenticator app was turned on for your account. If this was not you, turn \
                 it off under Manage account and change your password."
            }
            Self::AuthenticatorOff => {
                "The authenticator app of your account was turned off. If this was not you, \
                 change your password."
            }
            Self::RecoveryCodesReplaced => {
                "New recovery codes were made for your account. If this was not you, change \
                 your password and check Manage account."
            }
            Self::RemovedByAdministrator => {
                "The administrator removed your passkeys and authenticator app. Add them again \
                 under Manage account."
            }
            Self::RemovedByReset => {
                "A password reset removed passkeys or the authenticator app from your account. \
                 If this was not you, ask the administrator for help."
            }
            Self::UsernameChanged => {
                "The username of your account was changed. If this was not you, change your \
                 password and check Manage account."
            }
            Self::AddressAdded => {
                "An email address was confirmed for your account. If this was not you, change \
                 your password and check the address under Manage account."
            }
            Self::AddressChanged => {
                "The email address of your account was changed. If this was not you, change \
                 your password and check the address under Manage account."
            }
            Self::AddressRemoved => {
                "The email address was removed from your account, so a password reset can no \
                 longer reach you. If this was not you, change your password."
            }
            Self::OutsideAgentConnected => {
                "An outside agent was connected to your account, or got a token, and can use one \
                 of your agents as you. You can see until when, and cancel it, under Manage \
                 account, Connected agents. If this was not you, change your password."
            }
            Self::TooManyWrongTries => {
                "Ten wrong passwords or codes were typed in one of your sign-ins. That sign-in \
                 was signed out, or cannot change the account for a day. If this was not you, \
                 sign out and sign in again (a new sign-in can change the password at once), \
                 then change your password and end the sign-ins you do not know under Manage \
                 account."
            }
        }
    }
}

impl<C: RecordCodec> Repository<'_, C> {
    /// The mail settings warnings are queued with: the repository's own (tests) or the live
    /// ones, when mail is set up. This crate's own tests never read the live file: an
    /// administrator may fill it in on the server.
    pub(crate) fn warning_settings(&self) -> Option<Settings> {
        let live = || {
            if cfg!(test) {
                None
            } else {
                Settings::live().ok()
            }
        };
        self.mail.clone().or_else(live).filter(Settings::configured)
    }

    /// Queue the warning `message` (built for the address) of `kind` to `address`, whose
    /// lookup value is `to_lookup`, inside the change's transaction. True when it was queued,
    /// false when mail is not set up or a cap of its pool held it back.
    #[allow(clippy::too_many_arguments)]
    async fn queue_warning_to(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        user_id: &str,
        address: &str,
        to_lookup: &[u8],
        kind: &'static str,
        message: impl FnOnce(&str) -> Message,
        now: i64,
    ) -> anyhow::Result<bool> {
        let Some(settings) = self.warning_settings() else {
            return Ok(false);
        };
        let queued = self
            .store_mail(
                tx,
                &settings.limits,
                outbox::NewMail {
                    user_id,
                    kind,
                    to_lookup,
                    expires_at: now + 24 * 60 * 60,
                    content: self.seal(&message(address).to_value())?,
                },
                now,
            )
            .await?;
        if queued == outbox::Queued::Queued {
            mail::wake();
        }
        Ok(queued == outbox::Queued::Queued)
    }

    /// [`Self::queue_warning_to`] the account's confirmed address, when it has one. Its lookup
    /// value is read from the account row through the open transaction: asking the pool for a
    /// second connection while this one holds the write lock could wait for it.
    pub(crate) async fn queue_warning(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        account: &Value,
        kind: &'static str,
        message: impl FnOnce(&str) -> Message,
        now: i64,
    ) -> anyhow::Result<bool> {
        let Some(address) = account["email"]
            .as_str()
            .filter(|_| account["email_verified_at"].is_i64())
        else {
            return Ok(false);
        };
        let user_id = account["user_id"].as_str().unwrap_or_default();
        let to_lookup: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT email_lookup FROM user_accounts WHERE user_id=?")
                .bind(user_id)
                .fetch_optional(&mut **tx)
                .await?
                .flatten();
        let Some(to_lookup) = to_lookup else {
            return Ok(false);
        };
        self.queue_warning_to(tx, user_id, address, &to_lookup, kind, message, now)
            .await
    }

    /// Queue the `sign_in_changed` mail for `change`, when it sends one.
    pub(crate) async fn queue_sign_in_changed(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        account: &Value,
        change: Change,
        now: i64,
    ) -> anyhow::Result<()> {
        if let Some(sentence) = change.mail_sentence() {
            self.queue_warning(
                tx,
                account,
                "sign_in_changed",
                |to| mail::sign_in_changed_message(to, sentence),
                now,
            )
            .await?;
        }
        Ok(())
    }
}

impl<C: RecordCodec> Repository<'_, C> {
    /// An outside agent was connected to account `user`: queues the mail, and gives the text of
    /// the Notifications page entry, which the caller writes.
    pub async fn outside_agent_connected(
        &self,
        user: &str,
        now: i64,
    ) -> anyhow::Result<&'static str> {
        if let Some(account) = self.account_by_id(user).await? {
            let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
            let message = mail::outside_agent_connected_message;
            self.queue_warning(&mut tx, &account, "sign_in_changed", message, now)
                .await?;
            tx.commit().await?;
        }
        Ok(Change::OutsideAgentConnected.notice())
    }

    /// Whether the person behind sign-in `auth_key` of `user` showed it is them within the last
    /// 10 minutes: by signing in, or by confirming it (`POST /auth/reauth`). Only for connecting
    /// an outside agent; changes to the account itself always need the confirmation.
    pub async fn confirmed_recently(
        &self,
        user: &str,
        auth_key: &str,
        now: u64,
    ) -> anyhow::Result<bool> {
        // `authenticated_at` is written only when somebody signs in, never when a sign-in is
        // issued again (a changed factor) or made by the app (a test or an agent's browser).
        let record = self.sign_in_record(auth_key).await?.unwrap_or_default();
        let signed_in = record["authenticated_at"]
            .as_u64()
            .is_some_and(|at| record["user_id"] == user && at <= now && now - at < 600);
        if signed_in {
            return Ok(true);
        }
        let now = i64::try_from(now)?;
        crate::account_tokens::reauth_fresh(self.accounts, user, auth_key, now).await
    }
}

/// Write the Notifications page entry for `change`. The host logs a failure; it never undoes
/// the change already committed.
pub(crate) async fn announce<H: Host>(host: &H, user: &str, change: Change) {
    let _ = host.account_notice(user, change.notice()).await;
}
