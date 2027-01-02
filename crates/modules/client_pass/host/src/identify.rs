//! From a pass to the person it vouches for. The caller has checked the website the pass comes
//! from, that the chat is not paused, and the guest's own token.
use crate::{limits, seconds};
use anyhow::{anyhow, Result};
use appcore_client_pass::{check, key_id, Refusal, ValidLimits};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};
use webagent_accounts::client_connections::Connection;
use webagent_accounts::client_people::{Newcomer, Recognized, Vouched};
use webagent_accounts::groups::AccountsId;
use webagent_accounts::{client_group, Recent};
use webagent_accounts_host::group_accounts::GroupAccounts;
use webagent_app_state::App;
use webagent_host_core::now;

/// Refused passes of one address at one agent in a minute.
const REFUSED_PER_MINUTE: usize = 30;
/// Passes of one address at one agent judged at the same moment; the next ones wait their turn.
const JUDGED_AT_ONCE: usize = 4;
const DAY: u64 = 86_400;
/// The owner's list: a good pass that came too often.
pub(crate) const TOO_MANY: &str = "too_many";

/// The guest this browser was so far, from a token that the caller checked.
#[derive(Clone, Copy, Debug)]
pub struct KnownGuest<'a> {
    pub id: &'a str,
    pub generation: &'a str,
}

pub struct Asked<'a> {
    pub agent: &'a str,
    /// The accounts of `agent`.
    pub group: AccountsId,
    /// One of the agent's allowed websites.
    pub origin: &'a str,
    pub client: IpAddr,
    pub pass: &'a str,
    pub guest: Option<KnownGuest<'a>>,
}

pub enum Answer {
    /// Whatever the reason: it is only in the owner's list.
    Refused,
    TooMany,
    In(Arrived),
}

/// Who came in. Whether they may use the agent is not decided yet.
pub struct Arrived {
    pub account: Value,
    /// When the credential ends.
    pub expires: u64,
    /// What the credential is held to at every request ([`crate::credential::holds`]).
    pub vouched: Value,
    /// This browser's guest became this person: what it held is to be ended.
    pub was_guest: bool,
}

type Counted = (PathBuf, &'static str, String);

fn counts() -> &'static Mutex<Recent<Counted>> {
    static COUNTS: OnceLock<Mutex<Recent<Counted>>> = OnceLock::new();
    COUNTS.get_or_init(Mutex::default)
}

/// The turn of `address`: without it, passes sent at the same moment would all be judged before
/// the first refusal is counted. Nobody is refused for waiting.
async fn turn(address: &Counted) -> Result<OwnedSemaphorePermit> {
    static TURNS: OnceLock<Mutex<HashMap<Counted, Arc<Semaphore>>>> = OnceLock::new();
    let turns = {
        let mut all = TURNS.get_or_init(Mutex::default).lock().await;
        // One that is held or waited for has an owner besides this map.
        all.retain(|_, turns| Arc::strong_count(turns) > 1);
        all.entry(address.clone())
            .or_insert_with(|| Arc::new(Semaphore::new(JUDGED_AT_ONCE)))
            .clone()
    };
    Ok(turns.acquire_owned().await?)
}

pub async fn identify(app: &App, asked: Asked<'_>) -> Result<Answer> {
    // Only refused passes count here: everybody behind an office's one address is let in.
    let address = format!("{}\n{}", asked.agent, client_group(asked.client));
    let address = (app.store.root.clone(), "refused", address);
    let _turn = turn(&address).await?;
    if counts().lock().await.count(&address, now()) >= REFUSED_PER_MINUTE {
        return Ok(Answer::TooMany);
    }
    let answer = judge(app, &asked).await?;
    // A good pass that came too often is counted for its person, not for the address.
    if matches!(answer, Answer::Refused) {
        let mut counts = counts().lock().await;
        counts.hit(address, REFUSED_PER_MINUTE, 60, now());
    }
    Ok(answer)
}

async fn judge(app: &App, asked: &Asked<'_>) -> Result<Answer> {
    if asked.group.is_app() {
        return Ok(Answer::Refused);
    }
    let accounts = match GroupAccounts::open(&app.store, asked.group.clone()).await {
        Ok(accounts) => accounts,
        Err(error) => {
            tracing::warn!(%error, "A website's sign-in was refused: its accounts cannot be opened");
            return Ok(Answer::Refused);
        }
    };
    let repository = accounts.repository();
    let Some(connection) = repository.client_connection().await? else {
        return Ok(Answer::Refused);
    };
    if !connection.enabled {
        return Ok(Answer::Refused);
    }
    let limits = limits(app)?;
    // A key ID is looked up only among this connection's keys.
    let named = key_id(asked.pass);
    let checked = match &named {
        Ok(kid) => match repository.signing_key(&connection.id, kid).await {
            Ok(Some(key)) => check(asked.pass, &key, &limits, now()),
            Ok(None) => Err(Refusal::KeyUnknown),
            Err(error) => {
                tracing::warn!(%error, "A website's signing key cannot be read");
                return Ok(Answer::Refused);
            }
        },
        Err(refusal) => Err(*refusal),
    };
    let kid = named.as_deref().ok();
    let refuse = |reason: &'static str| {
        let connection = &connection.id;
        let repository = &repository;
        async move {
            let at = seconds(now());
            repository
                .note_refused_sign_in(connection, reason, asked.origin, kid, at)
                .await
        }
    };
    let person = match checked {
        Ok(person) => person,
        Err(refusal) => {
            refuse(refusal.code()).await?;
            return Ok(Answer::Refused);
        }
    };
    let kid = kid.ok_or_else(|| anyhow!("An accepted pass names its key"))?;
    let who = format!("{}\n{}", connection.id, person.subject);
    let often = usize::try_from(limits.passes_per_person_per_minute)?;
    let passes = (app.store.root.clone(), "accepted", who);
    if !counts().lock().await.hit(passes, often, 60, now()) {
        refuse(TOO_MANY).await?;
        return Ok(Answer::TooMany);
    }

    let vouched = Vouched {
        connection: &connection,
        kid,
        person: &person,
    };
    let initial = webagent_access::initial_user_access();
    let recognize = |newcomer| repository.recognize(vouched, newcomer, initial, seconds(now()));
    let mut was_guest = false;
    let mut recognized = recognize(Newcomer::Nobody).await?;
    if let (Recognized::Unknown, Some(guest)) = (&recognized, asked.guest) {
        recognized = recognize(Newcomer::Guest {
            id: guest.id,
            generation: guest.generation,
        })
        .await?;
        was_guest = matches!(&recognized, Recognized::Person(account)
            if account["user_id"] == guest.id);
    }
    if matches!(recognized, Recognized::Unknown | Recognized::OtherGuest) {
        if !room_for_one_more(app, &connection, &limits).await {
            refuse(TOO_MANY).await?;
            return Ok(Answer::TooMany);
        }
        // An agent leaves its group only while that is empty and the gate is held: asked again
        // under the gate, nobody is made in a group the agent has just left.
        let _making = app.gate.lock().await;
        if app.store.accounts_id_of_agent(asked.agent).await?.as_ref() != Some(&asked.group) {
            return Ok(Answer::Refused);
        }
        recognized = recognize(Newcomer::Account).await?;
    }
    Ok(match recognized {
        Recognized::Person(account) => Answer::In(Arrived {
            account,
            expires: person.credential_end(&limits, now()),
            vouched: vouched_for(&asked.group, &connection, kid),
            was_guest,
        }),
        _ => Answer::Refused,
    })
}

/// New people of one connection in a day, so a mistake at the client does not fill the app.
async fn room_for_one_more(app: &App, connection: &Connection, limits: &ValidLimits) -> bool {
    let counted = format!("client_pass_people:{}", connection.id);
    app.login_attempts
        .hit_shared(counted, limits.new_people_per_day, DAY, now())
        .await
}

fn vouched_for(group: &AccountsId, connection: &Connection, kid: &str) -> Value {
    json!({"accounts_id": group.as_str(), "connection_id": connection.id,
        "epoch": connection.epoch, "kid": kid})
}
