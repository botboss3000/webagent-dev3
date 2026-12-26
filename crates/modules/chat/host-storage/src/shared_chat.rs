//! App-plane session directory; conversation contents remain in the owner's encrypted store.
use anyhow::bail;
use anyhow::Result;
use serde_json::{json, Value};
use webagent_accounts_host::AccountsStore;
use webagent_host_core::StoreCore;
use webagent_storage_host::StorageStore;

/// App-plane directory repository owned by Chat; the handle's core supplies the pool and codec.
fn directory_repository(
    store: &StorageStore,
) -> webagent_chat::shared::DirectoryRepository<'_, StoreCore> {
    webagent_chat::shared::DirectoryRepository::new(&store.app_pool, &store.core)
}

/// The app-plane shared-session directory, invites and help requests. Methods on the storage handle; import the trait to call them on `Store`.
pub trait SharedChatStore {
    fn shared_schema<'a>(&'a self) -> impl std::future::Future<Output = Result<()>> + Send + 'a;
    fn register_shared_session<'a>(
        &'a self,
        owner: &'a str,
        sid: &'a str,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;
    fn shared_directory<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a;
    fn shared_is_participant<'a>(
        &'a self,
        sid: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a;
    /// (owner id, agent id, whether `user` has a participant row); `None` when the chat is not
    /// in the directory. One statement.
    fn shared_standing<'a>(
        &'a self,
        sid: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<(String, String, bool)>>> + Send + 'a;
    /// Takes `user` out of the chat; see `DirectoryRepository::leave`.
    fn shared_leave<'a>(
        &'a self,
        sid: &'a str,
        user: &'a str,
        revoke_invites: bool,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a;
    /// (people, chats): who loses access when `agent` stops sharing chats.
    fn shared_people_of_agent<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<(i64, i64)>> + Send + 'a;
    fn shared_sessions_for<'a>(
        &'a self,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a;
    fn shared_all_sessions<'a>(
        &'a self,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a;
    fn shared_participants<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a;
    fn shared_join<'a>(
        &'a self,
        sid: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a;
    /// Test accounts and real accounts never share a conversation: refused when exactly one
    /// of `owner` and `user` is a test account (plain flag, no decryption).
    fn refuse_test_mix<'a>(
        &'a self,
        owner: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;
    fn shared_invite_issue<'a>(
        &'a self,
        sid: &'a str,
        issuer: &'a str,
        request: &'a str,
        ttl: u64,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    fn shared_invites<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a;
    fn shared_invite_session<'a>(
        &'a self,
        token: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<String>>> + Send + 'a;
    fn shared_invite_redeem<'a>(
        &'a self,
        token: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<(String, bool)>> + Send + 'a;
    fn shared_invite_revoke<'a>(
        &'a self,
        sid: &'a str,
        id: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;
    fn shared_observe_audit<'a>(
        &'a self,
        sid: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;

    fn shared_help_request<'a>(
        &'a self,
        sid: &'a str,
        actor: &'a str,
        request: &'a str,
        asked_by_run: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;

    fn shared_invite_session_for<'a>(
        &'a self,
        token: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<String>>> + Send + 'a;
}

impl SharedChatStore for StorageStore {
    fn shared_schema<'a>(&'a self) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(async move { directory_repository(self).schema().await })
    }
    fn register_shared_session<'a>(
        &'a self,
        owner: &'a str,
        sid: &'a str,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(async move {
            directory_repository(self)
                .register_session(owner, sid, agent)
                .await
        })
    }
    fn shared_directory<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        webagent_boundary::future(async move { directory_repository(self).directory(sid).await })
    }
    fn shared_is_participant<'a>(
        &'a self,
        sid: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        webagent_boundary::future(async move {
            directory_repository(self).is_participant(sid, user).await
        })
    }
    fn shared_standing<'a>(
        &'a self,
        sid: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<(String, String, bool)>>> + Send + 'a {
        webagent_boundary::future(
            async move { directory_repository(self).standing(sid, user).await },
        )
    }
    fn shared_leave<'a>(
        &'a self,
        sid: &'a str,
        user: &'a str,
        revoke_invites: bool,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        webagent_boundary::future(async move {
            directory_repository(self)
                .leave(sid, user, revoke_invites)
                .await
        })
    }
    fn shared_people_of_agent<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<(i64, i64)>> + Send + 'a {
        webagent_boundary::future(
            async move { directory_repository(self).people_of_agent(agent).await },
        )
    }
    fn shared_sessions_for<'a>(
        &'a self,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        webagent_boundary::future(
            async move { directory_repository(self).sessions_for(user).await },
        )
    }
    fn shared_all_sessions<'a>(
        &'a self,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        webagent_boundary::future(async move { directory_repository(self).all_sessions().await })
    }
    fn shared_participants<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        webagent_boundary::future(async move { directory_repository(self).participants(sid).await })
    }
    fn shared_join<'a>(
        &'a self,
        sid: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        webagent_boundary::future(async move {
            if let Some(directory) = directory_repository(self).directory(sid).await? {
                self.refuse_test_mix(directory["owner_id"].as_str().unwrap_or(""), user)
                    .await?;
            }
            directory_repository(self)
                .join(sid, user, webagent_host_core::now())
                .await
        })
    }
    fn refuse_test_mix<'a>(
        &'a self,
        owner: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(async move {
            let accounts = self.accounts_repository();
            if accounts.is_test_account_id(owner).await?
                != accounts.is_test_account_id(user).await?
            {
                bail!("Test accounts and other accounts cannot share a conversation");
            }
            Ok(())
        })
    }
    fn shared_invite_issue<'a>(
        &'a self,
        sid: &'a str,
        issuer: &'a str,
        request: &'a str,
        ttl: u64,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            directory_repository(self)
                .invite_issue(sid, issuer, request, ttl, webagent_host_core::now())
                .await
        })
    }
    fn shared_invites<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        webagent_boundary::future(async move { directory_repository(self).invites(sid).await })
    }
    fn shared_invite_session<'a>(
        &'a self,
        token: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<String>>> + Send + 'a {
        webagent_boundary::future(async move {
            directory_repository(self)
                .invite_session(token, webagent_host_core::now())
                .await
        })
    }
    fn shared_invite_redeem<'a>(
        &'a self,
        token: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<(String, bool)>> + Send + 'a {
        webagent_boundary::future(async move {
            let directory = match self.shared_invite_session(token).await? {
                Some(sid) => directory_repository(self).directory(&sid).await?,
                None => None,
            };
            if let Some(directory) = directory {
                self.refuse_test_mix(directory["owner_id"].as_str().unwrap_or(""), user)
                    .await?;
            }
            directory_repository(self)
                .invite_redeem(token, user, webagent_host_core::now())
                .await
        })
    }
    fn shared_invite_revoke<'a>(
        &'a self,
        sid: &'a str,
        id: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(
            async move { directory_repository(self).invite_revoke(sid, id).await },
        )
    }
    fn shared_observe_audit<'a>(
        &'a self,
        sid: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(async move {
            directory_repository(self)
                .observe_audit(sid, user, webagent_host_core::now())
                .await
        })
    }
    fn shared_help_request<'a>(
        &'a self,
        sid: &'a str,
        actor: &'a str,
        request: &'a str,
        asked_by_run: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            let key = format!("shared_help:{sid}");
            let receipt = format!("receipt:session:{sid}:help:{actor}:{request}");
            let mut tx = self.pool.begin().await?;
            sqlx::query("UPDATE docs SET key=key WHERE key=?")
                .bind(format!("session:{sid}"))
                .execute(&mut *tx)
                .await?;
            if let Some(raw) =
                sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                    .bind(&receipt)
                    .fetch_optional(&mut *tx)
                    .await?
            {
                tx.commit().await?;
                return self.unseal(&raw);
            }
            let current = sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                .bind(&key)
                .fetch_optional(&mut *tx)
                .await?
                .map(|raw| self.unseal(&raw))
                .transpose()?;
            let value = if let Some(mut current) = current.filter(|v| v["status"] == "pending") {
                // The agent joins a request the person made: it is told the outcome as well.
                if current["asked_by_run"].is_null() && asked_by_run.is_some() {
                    current["asked_by_run"] = json!(asked_by_run);
                    self.write_document(&mut tx, &key, &current).await?;
                }
                current
            } else {
                let value = json!({"id":uuid::Uuid::new_v4().to_string(),"status":"pending","requested_by":actor,"requested_at":webagent_host_core::now(),
                    "asked_by_run":asked_by_run});
                self.write_document(&mut tx, &key, &value).await?;
                sqlx::query(
                    "INSERT INTO events(session_id,kind,payload) VALUES(?,'help_changed',?)",
                )
                .bind(sid)
                .bind(self.encode_user_record(&value)?)
                .execute(&mut *tx)
                .await?;
                let event_key = format!(
                    "help:{}",
                    value["id"]
                        .as_str()
                        .expect("the help request was built with its id")
                );
                self.stage_notification(
                    &mut tx,
                    &event_key,
                    "session.help_requested",
                    sid,
                    None,
                    Some("pending"),
                )
                .await?;
                sqlx::query("UPDATE notification_stage SET actor=? WHERE event_id=?")
                    .bind(actor)
                    .bind(format!("{}:{event_key}", self.user_id))
                    .execute(&mut *tx)
                    .await?;
                value
            };
            if let (Some(run), Some(help)) = (asked_by_run, value["id"].as_str()) {
                webagent_person_requests::requests::help_asked_in(
                    &mut tx, self, sid, run, request, help,
                )
                .await?;
            }
            self.write_document(&mut tx, &receipt, &value).await?;
            tx.commit().await?;
            Ok(value)
        })
    }
    fn shared_invite_session_for<'a>(
        &'a self,
        token: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<String>>> + Send + 'a {
        webagent_boundary::future(async move {
            directory_repository(self)
                .invite_session_for(token, user, webagent_host_core::now())
                .await
        })
    }
}
