//! `StoreCore` entry points for metadata-only lifecycle notifications. Every module stages
//! notifications inside its own write transaction, so these methods live on the shared
//! handle; the rules and SQL are in `webagent_notifications`, and this adapter supplies the
//! handle's identity, pools and record codec.
use crate::StoreCore;
use anyhow::Result;
use serde_json::Value;
use sqlx::{Sqlite, Transaction};
use webagent_notifications::staging::Notice;
use webagent_notifications::{outbox, Source};

impl StoreCore {
    /// Whether `sid` is a hidden Chat designer session (docs/designer-agent.md): it raises no notification, push,
    /// unread count or sound; its page reads the result itself.
    async fn hidden_session(&self, tx: &mut Transaction<'_, Sqlite>, sid: &str) -> Result<bool> {
        let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!("session:{sid}"))
            .fetch_optional(&mut **tx)
            .await?;
        Ok(match raw {
            Some(raw) => self.unseal(&raw)?["designer_hidden"] == true,
            None => false,
        })
    }

    fn notification_source(&self) -> Source<'_> {
        Source {
            user_id: &self.user_id,
            agent_id: &self.agent_id,
        }
    }

    /// Stage a notification inside the lifecycle owner's transaction `tx`. Called only from
    /// that owner's transaction; no caller payload is copied.
    pub async fn stage_notification(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        event_key: &str,
        kind: &str,
        sid: &str,
        rid: Option<&str>,
        status: Option<&str>,
    ) -> Result<()> {
        if self.hidden_session(tx, sid).await? {
            return Ok(());
        }
        let notice = Notice {
            event_key,
            kind,
            session_id: sid,
            run_id: rid,
            status,
        };
        outbox::stage(tx, &self.notification_source(), &notice, |raw| {
            self.unseal(raw)
        })
        .await
    }

    /// Stage the notification a persisted `run` checkpoint produces, if any, inside `tx`.
    pub async fn stage_run_notification(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        run: &Value,
    ) -> Result<()> {
        if let Some(sid) = run["session_id"].as_str() {
            if self.hidden_session(tx, sid).await? {
                return Ok(());
            }
        }
        outbox::stage_run(tx, &self.notification_source(), run, |raw| self.unseal(raw)).await
    }

    /// Stage the alerts of a request for staff inside the transaction `tx` that makes it, one for
    /// each of `recipients`; see `webagent_notifications::push::help::stage`.
    pub async fn stage_help_push(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        request: &webagent_notifications::push::help::Request<'_>,
        recipients: &[String],
    ) -> Result<()> {
        if self.hidden_session(tx, request.session_id).await? {
            return Ok(());
        }
        webagent_notifications::push::help::stage(tx, request, recipients).await
    }

    /// Relay this handle's committed staging rows into the application outbox.
    pub async fn relay_notifications(&self) -> Result<usize> {
        outbox::relay(&self.app_pool, &self.pool, &self.user_id).await
    }

    /// Apply outbox retention as of `now`.
    pub async fn prune_notifications(&self, now: i64) -> Result<usize> {
        outbox::prune(&self.app_pool, now).await
    }

    /// One outbox page after `since`; see `webagent_notifications::outbox::page`.
    pub async fn notification_page(&self, since: i64, limit: i64) -> Result<Value> {
        outbox::page(&self.app_pool, since, limit).await
    }
}
