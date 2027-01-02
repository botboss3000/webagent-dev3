//! People a client's own website vouches for: found by connection and the client's ID for them,
//! never by name or address (docs/website-sign-in.md).
use crate::client_connections::{holds, key_used, Connection, USE_WRITTEN_EVERY};
use crate::{InitialAccess, RecordCodec, Repository};
use anyhow::{anyhow, ensure, Result};
use appcore_client_pass::Person;
use ring::hmac;
use serde_json::{json, Value};
use sqlx::{Row, Sqlite, Transaction};

/// A pass that was accepted: by which connection, as it was then, and by which key.
#[derive(Clone, Copy, Debug)]
pub struct Vouched<'a> {
    pub connection: &'a Connection,
    pub kid: &'a str,
    pub person: &'a Person,
}

/// Who somebody becomes that the connection has not brought before.
#[derive(Clone, Copy, Debug)]
pub enum Newcomer<'a> {
    /// Nobody: only look.
    Nobody,
    /// The guest this browser was so far, whose own token the caller checked: same ID, same chats.
    Guest {
        id: &'a str,
        generation: &'a str,
    },
    Account,
}

#[derive(Debug, PartialEq)]
pub enum Recognized {
    /// The account, as every other reading of one gives it.
    Person(Value),
    /// The connection has not brought this person before, and [`Newcomer::Nobody`] was asked.
    Unknown,
    /// The guest is not one that can become a person here, or changed meanwhile.
    OtherGuest,
    /// The connection went off or lost the key since the pass was checked.
    Ended,
}

const NAME: &str = "Website visitor";

impl<C: RecordCodec> Repository<'_, C> {
    /// The value a person is found by. The client's ID counts exactly as given.
    pub(crate) async fn subject_lookup(&self, connection: &str, subject: &str) -> Result<Vec<u8>> {
        let key = self.address_lookup_key().await?;
        // Neither a connection's ID nor an accepted subject holds a zero byte.
        let text = format!("client person\0pass\0{connection}\0{subject}");
        Ok(hmac::sign(&key, text.as_bytes()).as_ref().to_vec())
    }

    /// The person of an accepted pass, in one transaction with the check that it still counts.
    /// A new person is a Member and active at once: the client vouched for them. An account that
    /// was suspended or blocked is returned as it is, and the caller's usual checks refuse it.
    pub async fn recognize(
        &self,
        vouched: Vouched<'_>,
        newcomer: Newcomer<'_>,
        initial: InitialAccess<'_>,
        now: i64,
    ) -> Result<Recognized> {
        ensure!(!self.is_app(), "Only a client group has such people");
        initial.validate()?;
        let Vouched {
            connection,
            kid,
            person,
        } = vouched;
        let lookup = self.subject_lookup(&connection.id, &person.subject).await?;
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        if !holds(&mut tx, &connection.id, connection.epoch, kid).await? {
            return Ok(Recognized::Ended);
        }
        key_used(&mut tx, kid, now).await?;

        let known = sqlx::query(
            "SELECT user_id,value,last_seen_at FROM client_identities
            WHERE connection_id=? AND subject_lookup=?",
        )
        .bind(&connection.id)
        .bind(&lookup)
        .fetch_optional(&mut *tx)
        .await?;
        let identity = json!({"connection_id": connection.id, "subject": person.subject,
            "name": person.name, "email": person.email});
        if let Some(row) = known {
            let user: String = row.try_get("user_id")?;
            let before = self.unseal(&row.try_get::<Vec<u8>, _>("value")?)?;
            ensure!(
                before["connection_id"] == identity["connection_id"]
                    && before["subject"] == identity["subject"],
                "A website identity was moved"
            );
            if before != identity
                || row.try_get::<i64, _>("last_seen_at")? <= now - USE_WRITTEN_EVERY
            {
                sqlx::query(
                    "UPDATE client_identities SET value=?,last_seen_at=?
                    WHERE connection_id=? AND subject_lookup=?",
                )
                .bind(self.seal(&identity)?)
                .bind(now)
                .bind(&connection.id)
                .bind(&lookup)
                .execute(&mut *tx)
                .await?;
            }
            if before["name"] != identity["name"] {
                self.show_name(&mut tx, &user, shown(person)).await?;
            }
            let account = self.account_in(&mut tx, &user).await?;
            tx.commit().await?;
            return Ok(Recognized::Person(crate::access_records::state(&account)));
        }

        let account = match newcomer {
            Newcomer::Nobody => return Ok(Recognized::Unknown),
            Newcomer::Guest { id, generation } => {
                match self.guest_in(&mut tx, id, generation, initial).await? {
                    Some(account) => {
                        self.show_name(&mut tx, id, shown(person)).await?;
                        account
                    }
                    None => return Ok(Recognized::OtherGuest),
                }
            }
            Newcomer::Account => self.person_in(&mut tx, shown(person), initial).await?,
        };
        let user = account["user_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Account has no stable identity"))?;
        sqlx::query("INSERT INTO client_identities VALUES(?,?,?,?,?,?)")
            .bind(&connection.id)
            .bind(&lookup)
            .bind(user)
            .bind(self.seal(&identity)?)
            .bind(now)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        let new = matches!(newcomer, Newcomer::Account);
        if new {
            self.expect_account(user).await?;
        }
        tx.commit().await?;
        if new {
            self.index_account(user).await;
        }
        Ok(Recognized::Person(crate::access_records::state(&account)))
    }

    /// A new account without a password: the website is its only way in. The name of the account
    /// is not its ID, by which guests are told apart.
    async fn person_in(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        name: &str,
        initial: InitialAccess<'_>,
    ) -> Result<Value> {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let username = new_username();
        let account = json!({"user_id": id, "username": username, "password_hash": null,
            "generation": uuid::Uuid::new_v4().to_string(), "is_approved": true,
            "status": "active", "role": initial.role, "tier_id": initial.tier_id,
            "access_revision": 1});
        let profile = json!({"user_id": id, "display_name": name,
            "is_admin": initial.profile_is_admin, "default_agent_id": null,
            "last_login_at": null, "source_channel": "client_website"});
        crate::account_rows::insert(tx, &id, &username, &self.seal(&account)?, false).await?;
        sqlx::query("INSERT INTO user_profiles(user_id,value) VALUES(?,?)")
            .bind(&id)
            .bind(self.seal(&profile)?)
            .execute(&mut **tx)
            .await?;
        let entry = json!({"user_id": id, "role": initial.role});
        crate::repository::audit(tx, self, "account_created", &entry).await?;
        Ok(account)
    }

    /// Makes the guest `id` a person: same ID and chats, a new generation, so what the guest's
    /// browser holds ends. `None`: no plain guest of this group, or changed since `generation`.
    async fn guest_in(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        id: &str,
        generation: &str,
        initial: InitialAccess<'_>,
    ) -> Result<Option<Value>> {
        let Some(mut account) = crate::repository::plain_guest(tx, self, id).await? else {
            return Ok(None);
        };
        if account["status"] != "active"
            || account["is_approved"] != true
            || account["outside_visitor"] == true
            || account["generation"] != generation
        {
            return Ok(None);
        }
        let username = new_username();
        account["username"] = json!(username);
        account["generation"] = json!(uuid::Uuid::new_v4().to_string());
        account["role"] = json!(initial.role);
        account["tier_id"] = json!(initial.tier_id);
        account["access_revision"] = json!(account["access_revision"].as_u64().unwrap_or(0) + 1);
        crate::account_rows::update(tx, id, Some(&username), &self.seal(&account)?).await?;
        crate::repository::audit(tx, self, "account_upgraded", &json!({"user_id": id})).await?;
        Ok(Some(account))
    }

    async fn show_name(
        &self,
        tx: &mut Transaction<'_, Sqlite>,
        user: &str,
        name: &str,
    ) -> Result<()> {
        let sealed: Vec<u8> = sqlx::query_scalar("SELECT value FROM user_profiles WHERE user_id=?")
            .bind(user)
            .fetch_one(&mut **tx)
            .await?;
        let mut profile = self.unseal(&sealed)?;
        profile["display_name"] = json!(name);
        sqlx::query("UPDATE user_profiles SET value=? WHERE user_id=?")
            .bind(self.seal(&profile)?)
            .bind(user)
            .execute(&mut **tx)
            .await?;
        Ok(())
    }
}

fn shown(person: &Person) -> &str {
    person.name.as_deref().unwrap_or(NAME)
}

fn new_username() -> String {
    format!("website-{}", uuid::Uuid::new_v4().simple())
}
