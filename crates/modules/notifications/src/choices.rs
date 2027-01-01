//! What a person wants to hear about (docs/agent-notifications.md): for each type of notification
//! whether it is kept on their Notifications page and whether it goes to their phone, for each
//! agent whether it notifies at all, and where an agent differs from the general choice. Only what
//! differs from the shipped choices is stored, so a new agent is on and a new type starts as
//! shipped. The one reader and writer of `notification_choices` (application plane).
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};
use sqlx::{SqliteConnection, SqlitePool};

/// Whether a type is kept at, or sent to, one place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// The person cannot switch it off.
    Always,
    /// The person decides; the value holds until they do.
    Choice(bool),
    /// Nothing of this type goes there.
    Never,
}

/// One type of notification.
#[derive(Clone, Copy, Debug)]
pub struct Type {
    pub id: &'static str,
    /// It comes from an agent, so an agent can differ from the general choice.
    pub agent: bool,
    pub page: Place,
    pub phone: Place,
}

const fn row(id: &'static str, agent: bool, page: Place, phone: Place) -> Type {
    Type {
        id,
        agent,
        page,
        phone,
    }
}

pub const NEEDS: &str = "needs";
pub const HELP: &str = "help";
pub const FAILED: &str = "failed";
pub const FINISHED: &str = "finished";
pub const RESUMED: &str = "resumed";
pub const SCHEDULED: &str = "scheduled";
pub const MESSAGE: &str = "message";
pub const MODEL: &str = "model";

/// Every type, in the order the page shows them.
pub const TYPES: [Type; 12] = [
    row(NEEDS, true, Place::Choice(true), Place::Choice(true)),
    row(HELP, true, Place::Choice(true), Place::Choice(true)),
    row(FAILED, true, Place::Choice(true), Place::Choice(true)),
    row(FINISHED, true, Place::Choice(true), Place::Choice(true)),
    row(RESUMED, true, Place::Choice(true), Place::Choice(false)),
    row(SCHEDULED, true, Place::Choice(true), Place::Choice(true)),
    row(MESSAGE, false, Place::Always, Place::Choice(true)),
    row("announce", false, Place::Always, Place::Never),
    row(MODEL, false, Place::Choice(true), Place::Choice(true)),
    row("security", false, Place::Always, Place::Never),
    row("billing", false, Place::Choice(true), Place::Never),
    row("storage", false, Place::Choice(true), Place::Never),
];

/// Most agents one person can have choices for.
const MAX_AGENTS: usize = 500;

/// The type `id`, if there is one.
#[must_use]
pub fn find(id: &str) -> Option<&'static Type> {
    TYPES.iter().find(|one| one.id == id)
}

/// The type of an entry of the app itself (`user_notices.kind`); `None` for a kind of no type,
/// which is always shown.
#[must_use]
pub fn type_of_notice(kind: &str) -> Option<&'static str> {
    match kind {
        "account_security" | "device" => Some("security"),
        kind if kind.starts_with("storage") => Some("storage"),
        kind if kind.starts_with("billing_") => Some("billing"),
        kind if kind.starts_with("model_") => Some(MODEL),
        _ => None,
    }
}

/// One person's choices, as checked by [`Choices::parse`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Choices {
    /// type → `{"page": bool, "phone": bool}`, either may be missing.
    types: Map<String, Value>,
    /// agent → `{"on": bool, "types": {…}}`, either may be missing.
    agents: Map<String, Value>,
}

/// `{"<type>": {"page"?: bool, "phone"?: bool}}`, without types that say nothing.
fn parse_types(value: &Value, only_agents: bool) -> Result<Map<String, Value>> {
    let Some(given) = value.as_object() else {
        bail!("Notification types must be an object");
    };
    let mut kept = Map::new();
    for (id, ways) in given {
        let Some(known) = find(id).filter(|known| known.agent || !only_agents) else {
            bail!("Unknown notification type {id:?}");
        };
        let Some(ways) = ways.as_object() else {
            bail!("A notification type holds page and phone");
        };
        for (way, on) in ways {
            let place = match way.as_str() {
                "page" => known.page,
                "phone" => known.phone,
                _ => bail!("A notification type holds page and phone"),
            };
            if !on.is_boolean() || !matches!(place, Place::Choice(_)) {
                bail!("{way} of {id:?} cannot be set");
            }
        }
        if !ways.is_empty() {
            kept.insert(id.clone(), json!(ways));
        }
    }
    Ok(kept)
}

fn agent_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b':'))
}

impl Choices {
    /// Checks choices as [`Self::view`] gives them; anything unknown is refused.
    pub fn parse(value: &Value) -> Result<Self> {
        let types = parse_types(&value["types"], false)?;
        let Some(given) = value["agents"].as_object() else {
            bail!("agents must be an object");
        };
        if given.len() > MAX_AGENTS {
            bail!("Too many agents");
        }
        let mut agents = Map::new();
        for (id, choice) in given {
            let Some(choice) = choice.as_object().filter(|_| agent_id(id)) else {
                bail!("Invalid agent choice");
            };
            if let Some(unknown) = choice.keys().find(|key| *key != "on" && *key != "types") {
                bail!("Unknown agent choice {unknown:?}");
            }
            let mut kept = Map::new();
            match choice.get("on") {
                None | Some(Value::Bool(true)) => {}
                Some(Value::Bool(false)) => {
                    kept.insert("on".into(), json!(false));
                }
                Some(_) => bail!("on must be true or false"),
            }
            if let Some(types) = choice.get("types") {
                let types = parse_types(types, true)?;
                if !types.is_empty() {
                    kept.insert("types".into(), json!(types));
                }
            }
            if !kept.is_empty() {
                agents.insert(id.clone(), json!(kept));
            }
        }
        Ok(Self { types, agents })
    }

    #[must_use]
    pub fn view(&self) -> Value {
        json!({"types": self.types, "agents": self.agents})
    }

    /// Whether `agent` notifies at all. One the person never decided about does.
    #[must_use]
    pub fn on(&self, agent: &str) -> bool {
        self.agents
            .get(agent)
            .is_none_or(|choice| choice["on"] != json!(false))
    }

    fn way(&self, kind: &str, agent: Option<&str>, way: &str) -> bool {
        let Some(known) = find(kind) else {
            return true;
        };
        if agent.is_some_and(|agent| !self.on(agent)) {
            return false;
        }
        let shipped = match if way == "page" {
            known.page
        } else {
            known.phone
        } {
            Place::Always => return true,
            Place::Never => return false,
            Place::Choice(shipped) => shipped,
        };
        agent
            .and_then(|agent| self.agents.get(agent))
            .and_then(|choice| choice["types"][kind][way].as_bool())
            .or_else(|| self.types.get(kind).and_then(|ways| ways[way].as_bool()))
            .unwrap_or(shipped)
    }

    /// Whether type `kind`, from `agent` when it comes from one, is kept on the page.
    #[must_use]
    pub fn page(&self, kind: &str, agent: Option<&str>) -> bool {
        self.way(kind, agent, "page")
    }

    /// Whether type `kind`, from `agent` when it comes from one, goes to the phone.
    #[must_use]
    pub fn phone(&self, kind: &str, agent: Option<&str>) -> bool {
        self.way(kind, agent, "phone")
    }

    /// Whether an entry of the app itself is shown on the page.
    #[must_use]
    pub fn shows_notice(&self, kind: &str) -> bool {
        type_of_notice(kind).is_none_or(|kind| self.page(kind, None))
    }

    /// Leaves in `page` (`{"notices", "unread"}`) only the app's entries this person keeps.
    pub fn keep_notices(&self, page: &mut Value) {
        let Some(notices) = page["notices"].as_array_mut() else {
            return;
        };
        notices.retain(|notice| self.shows_notice(notice["kind"].as_str().unwrap_or_default()));
        let unread = notices
            .iter()
            .filter(|notice| notice["read_at"].is_null())
            .count();
        page["unread"] = json!(unread);
    }
}

/// What the page needs to draw the choices: each type with what was shipped and what can be set.
#[must_use]
pub fn types_view() -> Value {
    let place = |place: Place| match place {
        Place::Always => json!("always"),
        Place::Never => json!("never"),
        Place::Choice(on) => json!(on),
    };
    TYPES
        .iter()
        .map(|one| {
            json!({"id": one.id, "agent": one.agent, "page": place(one.page), "phone": place(one.phone)})
        })
        .collect()
}

pub(crate) async fn schema(pool: &SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS notification_choices(
            user_id TEXT PRIMARY KEY,revision INTEGER NOT NULL,body TEXT NOT NULL);",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// The person's choices and their revision (0: never changed).
pub async fn read(pool: &SqlitePool, user: &str) -> Result<(Choices, i64)> {
    let row: Option<(i64, String)> =
        sqlx::query_as("SELECT revision,body FROM notification_choices WHERE user_id=?")
            .bind(user)
            .fetch_optional(pool)
            .await?;
    let Some((revision, body)) = row else {
        return Ok((Choices::default(), 0));
    };
    Ok((Choices::parse(&serde_json::from_str(&body)?)?, revision))
}

/// Saves `choices` over revision `over`. `None` when they were changed since.
pub async fn write(
    pool: &SqlitePool,
    user: &str,
    choices: &Choices,
    over: i64,
) -> Result<Option<i64>> {
    Ok(sqlx::query_scalar(
        "INSERT INTO notification_choices(user_id,revision,body) SELECT ?1,1,?2 \
         WHERE ?3=0 OR EXISTS(SELECT 1 FROM notification_choices WHERE user_id=?1) \
         ON CONFLICT(user_id) DO UPDATE SET revision=revision+1,body=excluded.body \
         WHERE revision=?3 RETURNING revision",
    )
    .bind(user)
    .bind(choices.view().to_string())
    .bind(over)
    .fetch_optional(pool)
    .await?)
}

/// Deletes a deleted account's choices.
pub(crate) async fn forget_person(conn: &mut SqliteConnection, user: &str) -> Result<()> {
    sqlx::query("DELETE FROM notification_choices WHERE user_id=?")
        .bind(user)
        .execute(conn)
        .await?;
    Ok(())
}

#[cfg(test)]
#[path = "choices_tests.rs"]
mod tests;
