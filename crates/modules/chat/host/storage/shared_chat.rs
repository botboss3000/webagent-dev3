//! Shared-session work that needs root-compiled storage (account planes, run publication and
//! notifications). The directory and invites themselves are
//! `webagent_chat_host_storage::SharedChatStore`; staff and their requests are in `staff.rs`.
use super::people_messages;
use super::staff;
use super::*;
use webagent_access::chat_people::{self, HistoryFrom, Person};
use webagent_chat_host_storage::SharedChatStore;
use webagent_store_host::participation::ParticipationStoreExt;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::shared_chat::SharedSessionStoreExt;
    use webagent_chat::shared::NewLink;
    #[tokio::test]
    async fn backfill_skips_an_unreadable_account_and_runs_once_per_account() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        let id = |account: Value| account["user_id"].as_str().unwrap().to_owned();
        let good = id(store
            .create_user_account("good", "long-hash-placeholder")
            .await
            .unwrap());
        let bad = id(store
            .create_user_account("bad", "long-hash-placeholder")
            .await
            .unwrap());
        store
            .for_user(&good)
            .await
            .unwrap()
            .put(
                "session:older",
                &json!({"id":"older","agent_id":"shared_default"}),
            )
            .await
            .unwrap();
        // A folder where the database file belongs: this account cannot be opened.
        let blocked = root.path().join("user_data").join(&bad);
        std::fs::create_dir_all(blocked.join(format!("{bad}.db"))).unwrap();
        store.backfill_shared_directory().await.unwrap();
        assert!(store.shared_directory("older").await.unwrap().is_some());
        let marked = |user: &str| format!("shared_directory_backfilled:{user}");
        assert!(store.get(&marked(&good)).await.unwrap().is_some());
        assert!(store.get(&marked(&bad)).await.unwrap().is_none());
        // Once marked, an account is not read again.
        store
            .for_user(&good)
            .await
            .unwrap()
            .put(
                "session:newer",
                &json!({"id":"newer","agent_id":"shared_default"}),
            )
            .await
            .unwrap();
        store.backfill_shared_directory().await.unwrap();
        assert!(store.shared_directory("newer").await.unwrap().is_none());
    }
    #[tokio::test]
    async fn invitations_are_single_use_hashed_and_shared_directory_is_immutable() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .register_shared_session("admin", "chat-one", "shared_default")
            .await
            .unwrap();
        assert!(store
            .register_shared_session("other", "chat-one", "shared_default")
            .await
            .is_err());
        let issued = store
            .shared_invite_issue("chat-one", "admin", &NewLink::one_person("req-one", 86400))
            .await
            .unwrap();
        let token = issued["token"].as_str().unwrap().to_owned();
        let stored: String = sqlx::query_scalar("SELECT token_hash FROM shared_invitations")
            .fetch_one(&store.app_pool)
            .await
            .unwrap();
        assert_ne!(stored, token);
        let (a, b) = tokio::join!(
            store.shared_invite_redeem(&token, "first"),
            store.shared_invite_redeem(&token, "second")
        );
        assert_ne!(a.is_ok(), b.is_ok());
        assert_eq!(
            store.shared_participants("chat-one").await.unwrap().len(),
            2
        );
        assert_eq!(
            store.shared_sessions_for("unrelated").await.unwrap().len(),
            0
        );
    }
    #[tokio::test]
    async fn revoked_and_expired_invitations_fail() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .register_shared_session("admin", "chat-one", "shared_default")
            .await
            .unwrap();
        let issued = store
            .shared_invite_issue("chat-one", "admin", &NewLink::one_person("req-one", 86400))
            .await
            .unwrap();
        store
            .shared_invite_revoke("chat-one", issued["id"].as_str().unwrap(), None)
            .await
            .unwrap();
        assert!(store
            .shared_invite_redeem(issued["token"].as_str().unwrap(), "first")
            .await
            .is_err());
        let issued = store
            .shared_invite_issue("chat-one", "admin", &NewLink::one_person("req-two", 1))
            .await
            .unwrap();
        sqlx::query("UPDATE shared_invitations SET expires_at=0")
            .execute(&store.app_pool)
            .await
            .unwrap();
        assert!(store
            .shared_invite_redeem(issued["token"].as_str().unwrap(), "first")
            .await
            .is_err());
    }
}

/// Store methods of this file as a root-local extension trait (root split S1): the root's
/// `Store` can become a plain alias of the storage handle once no inherent impl remains.
pub(crate) trait SharedSessionStoreExt {
    async fn backfill_shared_directory(&self) -> Result<()>;
    /// Records on the chat (this store is its owner's) that `user` joined, left or was removed,
    /// with a line in the transcript and one in the People panel, in one transaction. Someone who
    /// comes in with the part from joining sees the chat from that line on. Someone who goes loses
    /// their messages still waiting in the queue. A repeat changes nothing and writes no line.
    /// True when a line was written. Staff who come in take the chat's request for help; the
    /// owner removing one of them sends all staff away and ends the request (`staff.rs`).
    async fn publish_shared_change(
        &self,
        sid: &str,
        user: &str,
        name: &str,
        role: &str,
        owner_name: &str,
        change: PersonChange,
    ) -> Result<bool>;
    /// Lets joined people invite others to the chat, or no longer. The new revision of the chat's
    /// people record; `None` when it is not `expected` any more.
    async fn set_people_invite(
        &self,
        sid: &str,
        allowed: bool,
        expected: u64,
    ) -> Result<Option<u64>>;
    /// Takes a message still waiting in the chat's queue back for `actor`, its author or the
    /// chat's owner. Nothing runs or reads it afterwards.
    async fn withdraw_queued(&self, sid: &str, rid: &str, actor: &str) -> Result<Withdrawal>;
}

/// What became of a request to take a waiting message back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Withdrawal {
    Done,
    /// It is not waiting (any more).
    NotWaiting,
    /// It is someone else's.
    NotTheirs,
}

/// What happened to a person in a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PersonChange {
    Joined {
        /// They see the whole chat, not only the part from this moment.
        whole_history: bool,
        /// Their account is a guest's.
        guest: bool,
    },
    /// Staff of the agent came in, if the chat is open to them at that moment.
    StaffJoined,
    Left,
    Removed,
}
impl PersonChange {
    /// A member with a link to the whole chat came in.
    #[cfg(test)]
    pub(crate) const JOINED_WHOLE: Self = Self::Joined {
        whole_history: true,
        guest: false,
    };

    /// The person's state in the chat's record, the kind of the transcript line and its text.
    fn describe(self, name: &str) -> (&'static str, &'static str, String) {
        match self {
            Self::Joined { .. } | Self::StaffJoined => (
                chat_people::JOINED,
                "participant_joined",
                format!("{name} joined this chat"),
            ),
            Self::Left => (
                chat_people::LEFT,
                "participant_left",
                format!("{name} left this chat"),
            ),
            Self::Removed => (
                chat_people::REMOVED,
                "participant_removed",
                format!("{name} was removed from this chat"),
            ),
        }
    }
}

/// The global marker of `backfill_shared_people`.
const PEOPLE_BACKFILLED: &str = "shared_people_backfilled";

/// The name `user` shows to others: the account id when none is set.
pub(crate) async fn shown_name(store: &Store, user: &str) -> Result<String> {
    let profile = store.user_profile(user).await?.unwrap_or_default();
    Ok(profile["display_name"].as_str().unwrap_or(user).to_owned())
}

/// Whether `user` is a guest account now.
pub(crate) async fn is_guest(store: &Store, user: &str) -> Result<bool> {
    let account = store.account_by_id(user).await?;
    Ok(account.is_some_and(|account| account["role"] == "guest"))
}

/// Records guests whose account is gone as having left, when the chat's record says they are in
/// but nobody has their access row: without a line, and only where such a guest exists.
async fn record_gone_guests(
    store: &Store,
    sid: &str,
    session: &mut Value,
    changing: &str,
    owner_name: &str,
) -> Result<bool> {
    let guests: Vec<(String, String)> = session["people"]["members"]
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(id, member)| {
            id.as_str() != changing
                && member["guest"] == true
                && member["state"] == chat_people::JOINED
        })
        .map(|(id, member)| (id.clone(), member["name"].as_str().unwrap_or(id).to_owned()))
        .collect();
    let mut changed = false;
    for (id, name) in guests {
        if store.shared_is_participant(sid, &id).await? {
            continue;
        }
        let person = Person {
            id: &id,
            name: &name,
            role: chat_people::PARTICIPANT,
            guest: true,
        };
        let owner = (store.current_user_id(), owner_name);
        changed |= chat_people::set_person(session, owner, &person, chat_people::LEFT, None);
    }
    Ok(changed)
}

/// Records everyone who joined a chat before the chat kept that record, without a transcript
/// line. Once per installation; an account that cannot be read is skipped and the marker left
/// out, so the next start tries again.
async fn backfill_shared_people(store: &Store) -> Result<()> {
    if store.get(PEOPLE_BACKFILLED).await?.is_some() {
        return Ok(());
    }
    let rows: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT p.session_id,p.user_id,s.owner_id FROM shared_participants p JOIN shared_sessions s ON s.session_id=p.session_id WHERE p.user_id<>s.owner_id ORDER BY p.session_id,p.joined_at",
    )
    .fetch_all(&store.app_pool)
    .await?;
    let mut complete = true;
    for (sid, user, owner) in rows {
        let recorded = async {
            let name = shown_name(store, &user).await?;
            let owner_name = shown_name(store, &owner).await?;
            let person = Person {
                id: &user,
                name: &name,
                role: chat_people::PARTICIPANT,
                guest: is_guest(store, &user).await?,
            };
            let owned = store.for_user(&owner).await?;
            let key = format!("session:{sid}");
            let mut tx = owned.pool.begin().await?;
            let Some(mut session) = locked_session(&owned, &mut tx, &key).await? else {
                return anyhow::Ok(());
            };
            if chat_people::set_person(
                &mut session,
                (owner.as_str(), owner_name.as_str()),
                &person,
                chat_people::JOINED,
                None,
            ) {
                owned.write_document(&mut tx, &key, &session).await?;
            }
            tx.commit().await?;
            Ok(())
        }
        .await;
        if let Err(error) = recorded {
            complete = false;
            tracing::warn!(%error, "Shared people backfill skipped an unreadable chat");
        }
    }
    if complete {
        store.put(PEOPLE_BACKFILLED, &json!({})).await?;
    }
    Ok(())
}

/// The chat's record read under the transaction's write lock; `None` when there is none.
pub(super) async fn locked_session(
    store: &Store,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    key: &str,
) -> Result<Option<Value>> {
    sqlx::query("UPDATE docs SET key=key WHERE key=?")
        .bind(key)
        .execute(&mut **tx)
        .await?;
    sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
        .bind(key)
        .fetch_optional(&mut **tx)
        .await?
        .map(|raw| store.unseal(&raw))
        .transpose()
}
/// A line about the chat's people or its request for staff: one in the transcript, which the agent
/// never reads as a message, and one in the People panel.
pub(super) struct Line<'a> {
    pub(super) kind: &'a str,
    /// Who it is about or whose doing it is.
    pub(super) author: &'a str,
    pub(super) name: Option<&'a str>,
    pub(super) text: &'a str,
    /// The body of its People row.
    pub(super) panel: Value,
}
/// Where a line stands in the chat, when it was written, and the number of its People row.
pub(super) struct Placed {
    pub(super) seq: i64,
    pub(super) at: i64,
    pub(super) panel: i64,
}
/// Writes `line`. It changes the chat's record (its last activity): read that again afterwards.
pub(super) async fn write_line(
    store: &Store,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    sid: &str,
    line: &Line<'_>,
) -> Result<Placed> {
    // A fresh id each time: someone who comes back is announced again.
    let rid = format!("{}:{}", line.kind, uuid::Uuid::new_v4());
    let id = format!("working:{rid}:notice");
    store
        .insert_working_message(tx, sid, &rid, &id, line.text)
        .await?;
    let meta = json!({"kind":line.kind,"author_id":line.author,"author_name":line.name,"context_eligible":false,"queued":false});
    store
        .write_document(tx, &format!("message_meta:{id}"), &meta)
        .await?;
    store
        .write_document(tx, &format!("message_meta:{rid}"), &meta)
        .await?;
    let (seq, at): (i64, i64) = sqlx::query_as("SELECT seq,created_at FROM chat WHERE id=?")
        .bind(&id)
        .fetch_one(&mut **tx)
        .await?;
    let row = people_messages::NewRow {
        id: &rid,
        author: line.author,
        kind: people_messages::LINE,
        body: &line.panel,
        created_at: at,
    };
    let panel = people_messages::insert_in(store, tx, sid, &row).await?;
    Ok(Placed { seq, at, panel })
}

/// `person`, who is not in the chat as staff, joined, left or was removed: their record and the
/// lines. `session` is the record as the transaction has it.
async fn person_change_in(
    store: &Store,
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    sid: &str,
    mut session: Value,
    person: &Person<'_>,
    owner_name: &str,
    change: PersonChange,
) -> Result<bool> {
    let owner = store.current_user_id();
    let key = format!("session:{sid}");
    let user = person.id;
    let (state, kind, text) = change.describe(&chat_people::shown_as(person.name, person.guest));
    let member = &session["people"]["members"][user];
    let joining = state == chat_people::JOINED;
    let announced = if joining {
        member["state"] != state
    } else {
        member.is_null() || member["state"] == chat_people::JOINED
    };
    let mut history = None;
    if announced {
        let line = Line {
            kind,
            author: user,
            name: Some(person.name),
            text: &text,
            panel: json!({"name":person.name,"guest":person.guest,"event":state}),
        };
        let placed = write_line(store, tx, sid, &line).await?;
        if let PersonChange::Joined { whole_history, .. } = change {
            // What this person sees starts with the line that says they came in.
            history = Some(if whole_history {
                HistoryFrom::Whole
            } else {
                HistoryFrom::From {
                    seq: placed.seq,
                    at: u64::try_from(placed.at)?,
                }
            });
            people_messages::mark_read_in(tx, sid, user, placed.panel).await?;
        } else {
            people_messages::forget_reads_in(tx, sid, user).await?;
        }
        // The line changed the chat's record (its last activity): go on from that one.
        session = locked_session(store, tx, &key)
            .await?
            .ok_or_else(|| anyhow!("Session not found"))?;
    }
    let mut changed = (announced || joining)
        && chat_people::set_person(&mut session, (owner, owner_name), person, state, history);
    if !joining {
        changed |= store
            .drop_queued(tx, sid, &mut session, user, |item| {
                item["message"]["author_id"] != user
            })
            .await?
            > 0;
    }
    changed |= record_gone_guests(store, sid, &mut session, user, owner_name).await?;
    if changed {
        store.write_document(tx, &key, &session).await?;
    }
    Ok(announced)
}
impl SharedSessionStoreExt for Store {
    /// Register each account's older sessions in the shared directory, once per account (new
    /// sessions register when they are created). An account that cannot be read is skipped
    /// and retried at the next start, so it never stops startup for everyone else.
    async fn backfill_shared_directory(&self) -> Result<()> {
        self.shared_schema().await?;
        for user in self.all_user_ids().await? {
            let marker = format!("shared_directory_backfilled:{user}");
            if self.get(&marker).await?.is_some() {
                continue;
            }
            let backfilled = async {
                let store = self.for_user(&user).await?;
                for session in store.list("session:").await? {
                    let Some(sid) = session["id"].as_str() else {
                        continue;
                    };
                    self.register_shared_session(
                        &user,
                        sid,
                        session["agent_id"].as_str().unwrap_or("shared_default"),
                    )
                    .await?;
                }
                anyhow::Ok(())
            }
            .await;
            match backfilled {
                Ok(()) => self.put(&marker, &json!({})).await?,
                Err(error) => {
                    tracing::warn!(%error, "Shared directory backfill skipped an unreadable account")
                }
            }
        }
        backfill_shared_people(self).await
    }
    async fn publish_shared_change(
        &self,
        sid: &str,
        user: &str,
        name: &str,
        role: &str,
        owner_name: &str,
        change: PersonChange,
    ) -> Result<bool> {
        let key = format!("session:{sid}");
        let former = staff::former(self, sid).await?;
        let _context_guard = self.context_gate.write().await;
        let mut tx = self.pool.begin().await?;
        let session = locked_session(self, &mut tx, &key)
            .await?
            .ok_or_else(|| anyhow!("Session not found"))?;
        let as_staff = session["operator_joined"][user] == true;
        let going = match change {
            PersonChange::Left if as_staff => Some(staff::Going::Leaves),
            PersonChange::Removed if as_staff => Some(staff::Going::SentAway),
            _ => None,
        };
        let who = (user, name);
        let announced = if change == PersonChange::StaffJoined {
            staff::join_in(self, &mut tx, sid, &session, who, owner_name).await?
        } else if let Some(going) = going {
            staff::go_in(self, &mut tx, sid, &session, who, owner_name, going).await?;
            true
        } else {
            let person = Person {
                id: user,
                name,
                role,
                guest: match change {
                    PersonChange::Joined { guest, .. } => guest,
                    _ => session["people"]["members"][user]["guest"] == true,
                },
            };
            person_change_in(self, &mut tx, sid, session, &person, owner_name, change).await?
        };
        if !former.is_empty() {
            staff::forget_former_in(self, &mut tx, sid, owner_name, &former).await?;
        }
        tx.commit().await?;
        self.context_cache
            .lock()
            .unwrap()
            .invalidate(&self.context_cache_key(sid));
        Ok(announced)
    }
    async fn set_people_invite(
        &self,
        sid: &str,
        allowed: bool,
        expected: u64,
    ) -> Result<Option<u64>> {
        let key = format!("session:{sid}");
        let _context_guard = self.context_gate.write().await;
        let mut tx = self.pool.begin().await?;
        let mut session = locked_session(self, &mut tx, &key)
            .await?
            .ok_or_else(|| anyhow!("Session not found"))?;
        let revision = |session: &Value| session["people"]["revision"].as_u64().unwrap_or(0);
        if revision(&session) != expected {
            return Ok(None);
        }
        if chat_people::set_invite(&mut session, allowed) {
            self.write_document(&mut tx, &key, &session).await?;
            tx.commit().await?;
            self.context_cache
                .lock()
                .unwrap()
                .invalidate(&self.context_cache_key(sid));
        }
        Ok(Some(revision(&session)))
    }
    async fn withdraw_queued(&self, sid: &str, rid: &str, actor: &str) -> Result<Withdrawal> {
        let key = format!("session:{sid}");
        let _context_guard = self.context_gate.write().await;
        let mut tx = self.pool.begin().await?;
        let Some(mut session) = locked_session(self, &mut tx, &key).await? else {
            return Ok(Withdrawal::NotWaiting);
        };
        let owner = self.current_user_id();
        let Some(author) = session["message_queue"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["message"]["run_id"] == rid)
            .map(|item| item["message"]["author_id"].as_str().unwrap_or(owner))
        else {
            return Ok(Withdrawal::NotWaiting);
        };
        if actor != owner && actor != author {
            return Ok(Withdrawal::NotTheirs);
        }
        self.drop_queued(&mut tx, sid, &mut session, actor, |item| {
            item["message"]["run_id"] != rid
        })
        .await?;
        self.write_document(&mut tx, &key, &session).await?;
        tx.commit().await?;
        self.context_cache
            .lock()
            .unwrap()
            .invalidate(&self.context_cache_key(sid));
        Ok(Withdrawal::Done)
    }
}

#[cfg(test)]
mod retry_tests {
    use super::*;
    use webagent_chat::shared::NewLink;
    #[tokio::test]
    async fn invitation_retry_preserves_token_and_expiration_without_storing_token() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).await.unwrap();
        store
            .register_shared_session("admin", "retry-chat", "shared_default")
            .await
            .unwrap();
        let one = store
            .shared_invite_issue("retry-chat", "admin", &NewLink::one_person("stable", 3600))
            .await
            .unwrap();
        let two = store
            .shared_invite_issue("retry-chat", "admin", &NewLink::one_person("stable", 3600))
            .await
            .unwrap();
        assert_eq!(one, two);
        assert!(store
            .shared_invite_issue("retry-chat", "admin", &NewLink::one_person("stable", 7200))
            .await
            .is_err());
        let token = one["token"].as_str().unwrap();
        let redeemed = store.shared_invite_redeem(token, "alice").await.unwrap();
        assert!(redeemed.1);
        let retry = store.shared_invite_redeem(token, "alice").await.unwrap();
        assert!(!retry.1);
        assert_eq!(
            store
                .shared_invite_session_for(token, "alice")
                .await
                .unwrap()
                .unwrap()
                .session_id,
            "retry-chat"
        );
        assert!(store
            .shared_invite_session_for(token, "bob")
            .await
            .unwrap()
            .is_none());
        assert!(store.shared_invite_redeem(token, "bob").await.is_err());
    }
}
