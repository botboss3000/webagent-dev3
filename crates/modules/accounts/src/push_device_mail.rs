//! The mail "notifications were turned on for a new device" (`docs/push-notifications.md`,
//! "Telling the person"). It is made before the transaction that turns the device on (the
//! account and the address key are read first, so queueing never waits on its own lock) and
//! queued inside that transaction, so a device is never on without it.
use sqlx::SqliteConnection;
use webagent_notifications::mail::{self, outbox, Limits, Settings};

use crate::{RecordCodec, Repository};

/// A sealed new-device mail, ready to queue.
pub struct DeviceMail {
    limits: Limits,
    to_lookup: Vec<u8>,
    content: Vec<u8>,
}

impl DeviceMail {
    /// Queue it for `user_id` inside the caller's transaction (call [`mail::wake`] after the
    /// commit). Returns whether it was queued; `false`: a sending cap held it back.
    pub async fn queue(
        &self,
        conn: &mut SqliteConnection,
        user_id: &str,
        now: i64,
    ) -> anyhow::Result<bool> {
        let mail = outbox::NewMail {
            user_id,
            kind: "push_device_added",
            to_lookup: &self.to_lookup,
            expires_at: now + 24 * 60 * 60,
            content: self.content.clone(),
        };
        Ok(outbox::queue(conn, &self.limits, mail, now).await? == outbox::Queued::Queued)
    }
}

impl<C: RecordCodec> Repository<'_, C> {
    /// The new-device mail for the account `user_id` (`device`: a name made from the browser's
    /// user-agent header), when mail is set up (`settings`) and the account has a verified
    /// address; `None` otherwise.
    pub async fn push_device_mail(
        &self,
        settings: Option<&Settings>,
        user_id: &str,
        device: &str,
    ) -> anyhow::Result<Option<DeviceMail>> {
        let Some(settings) = settings.filter(|settings| settings.configured()) else {
            return Ok(None);
        };
        let Some(account) = self.account_by_id(user_id).await? else {
            return Ok(None);
        };
        let Some(address) = account["email"]
            .as_str()
            .filter(|_| account["email_verified_at"].is_i64())
        else {
            return Ok(None);
        };
        let to_lookup =
            crate::address_lookup::lookup_with(&self.address_lookup_key().await?, address);
        // This mail goes straight to the outbox, not through `mail_stage`.
        let content =
            self.seal_app(&mail::push_device_added_message(address, device).to_value())?;
        Ok(Some(DeviceMail {
            limits: settings.limits,
            to_lookup,
            content,
        }))
    }
}
