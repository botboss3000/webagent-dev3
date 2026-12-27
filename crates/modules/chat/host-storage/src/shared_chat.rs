//! App-plane session directory; conversation contents remain in the owner's encrypted store.
use anyhow::bail;
use anyhow::Result;
use serde_json::{json, Value};
use webagent_accounts_host::AccountsStore;
use webagent_chat::shared::{Invitation, NewLink};
use webagent_chat::shared_settings::{Settings, FILE};
use webagent_host_core::StoreCore;
use webagent_storage_host::StorageStore;

/// App-plane directory repository owned by Chat; the handle's core supplies the pool and codec.
fn directory_repository(
    store: &StorageStore,
) -> webagent_chat::shared::DirectoryRepository<'_, StoreCore> {
    webagent_chat::shared::DirectoryRepository::new(&store.app_pool, &store.core)
}

/// The live shared-chat numbers (`config/chat/shared-chats.json`), or the defaults when the file
/// cannot be read (logged once per process; `--validate-assets` refuses an invalid file at release).
pub fn settings() -> Settings {
    const FILE_LIMIT: u64 = 64 * 1024;
    static WARNED: std::sync::Once = std::sync::Once::new();
    webagent_configuration::live::parsed(FILE, FILE_LIMIT, Settings::parse).unwrap_or_else(
        |error| {
            WARNED.call_once(|| {
                tracing::warn!(%error, "Shared chat settings unreadable; using the defaults");
            });
            Settings::default()
        },
    )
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
        revoke_all: bool,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a;
    /// The chats of `owner` that somebody else has joined.
    fn shared_joined_chats<'a>(
        &'a self,
        owner: &'a str,
    ) -> impl std::future::Future<Output = Result<std::collections::HashSet<String>>> + Send + 'a;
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
    /// Makes a link within the chat's number of open links; see `DirectoryRepository::invite_issue`.
    fn shared_invite_issue<'a>(
        &'a self,
        sid: &'a str,
        issuer: &'a str,
        link: &'a NewLink<'a>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a;
    /// (who made it, token) of a link that still lets somebody in, made again from its row.
    fn shared_invite_token<'a>(
        &'a self,
        sid: &'a str,
        id: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<(String, String)>>> + Send + 'a;
    /// The chat's links without tokens; `issuer`: only theirs.
    fn shared_invites<'a>(
        &'a self,
        sid: &'a str,
        issuer: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a;
    fn shared_invite_redeem<'a>(
        &'a self,
        token: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<(String, bool)>> + Send + 'a;
    /// Turns a link off; `issuer`: only if they made it. False when there is no such link.
    fn shared_invite_revoke<'a>(
        &'a self,
        sid: &'a str,
        id: &'a str,
        issuer: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a;
    /// Turns off every link of the chat that `owner` did not make.
    fn shared_revoke_invites_of_others<'a>(
        &'a self,
        sid: &'a str,
        owner: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;
    /// Deletes a deleted chat's people, links and audit rows; repeatable.
    fn shared_forget_chat<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;
    /// The chats of others `user` is in: session id, owner, agent and when they joined.
    fn shared_joined_by<'a>(
        &'a self,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<(String, String, String, i64)>>> + Send + 'a;
    /// Takes a deleted account out of every chat it joined; repeatable.
    fn shared_forget_person<'a>(
        &'a self,
        user: &'a str,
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

    /// The link `user` (empty: somebody not signed in) may use; see
    /// `DirectoryRepository::invite_session_for`. No place is taken.
    fn shared_invite_session_for<'a>(
        &'a self,
        token: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Invitation>>> + Send + 'a;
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
        revoke_all: bool,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        webagent_boundary::future(async move {
            directory_repository(self)
                .leave(sid, user, revoke_all)
                .await
        })
    }
    fn shared_joined_chats<'a>(
        &'a self,
        owner: &'a str,
    ) -> impl std::future::Future<Output = Result<std::collections::HashSet<String>>> + Send + 'a
    {
        webagent_boundary::future(
            async move { directory_repository(self).joined_chats(owner).await },
        )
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
        link: &'a NewLink<'a>,
    ) -> impl std::future::Future<Output = Result<Value>> + Send + 'a {
        webagent_boundary::future(async move {
            directory_repository(self)
                .invite_issue(
                    sid,
                    issuer,
                    link,
                    settings().open_links_per_chat,
                    webagent_host_core::now(),
                )
                .await
        })
    }
    fn shared_invite_token<'a>(
        &'a self,
        sid: &'a str,
        id: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<(String, String)>>> + Send + 'a {
        webagent_boundary::future(async move {
            directory_repository(self)
                .invite_token(sid, id, webagent_host_core::now())
                .await
        })
    }
    fn shared_invites<'a>(
        &'a self,
        sid: &'a str,
        issuer: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<Vec<Value>>> + Send + 'a {
        webagent_boundary::future(async move {
            directory_repository(self)
                .invites(sid, issuer, webagent_host_core::now())
                .await
        })
    }
    fn shared_invite_redeem<'a>(
        &'a self,
        token: &'a str,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<(String, bool)>> + Send + 'a {
        webagent_boundary::future(async move {
            let directory = match self.shared_invite_session_for(token, user).await? {
                Some(link) => {
                    directory_repository(self)
                        .directory(&link.session_id)
                        .await?
                }
                None => None,
            };
            if let Some(directory) = directory {
                self.refuse_test_mix(directory["owner_id"].as_str().unwrap_or(""), user)
                    .await?;
            }
            directory_repository(self)
                .invite_redeem(
                    token,
                    user,
                    settings().people_per_chat,
                    webagent_host_core::now(),
                )
                .await
        })
    }
    fn shared_invite_revoke<'a>(
        &'a self,
        sid: &'a str,
        id: &'a str,
        issuer: Option<&'a str>,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        webagent_boundary::future(async move {
            directory_repository(self)
                .invite_revoke(sid, id, issuer)
                .await
        })
    }
    fn shared_revoke_invites_of_others<'a>(
        &'a self,
        sid: &'a str,
        owner: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(async move {
            directory_repository(self)
                .revoke_invites_of_others(sid, owner)
                .await
        })
    }
    fn shared_forget_chat<'a>(
        &'a self,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(async move { directory_repository(self).forget_chat(sid).await })
    }
    fn shared_joined_by<'a>(
        &'a self,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<Vec<(String, String, String, i64)>>> + Send + 'a
    {
        webagent_boundary::future(async move { directory_repository(self).joined_by(user).await })
    }
    fn shared_forget_person<'a>(
        &'a self,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(
            async move { directory_repository(self).forget_person(user).await },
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
    ) -> impl std::future::Future<Output = Result<Option<Invitation>>> + Send + 'a {
        webagent_boundary::future(async move {
            directory_repository(self)
                .invite_session_for(token, user, webagent_host_core::now())
                .await
        })
    }
}
