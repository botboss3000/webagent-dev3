//! What a person wants to hear about (docs/agent-notifications.md): for each type of notification
//! whether it is kept on their Notifications page, pops up in the open app and with which sound,
//! and whether it goes to their phone, for each agent whether it notifies at all, and where an agent differs from the general choice. Only what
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
    /// A card in a corner of the open app; only for what the page keeps.
    pub popup: Place,
    pub phone: Place,
}

const fn row(id: &'static str, agent: bool, page: Place, popup: Place, phone: Place) -> Type {
    Type {
        id,
        agent,
        page,
        popup,
        phone,
    }
}

pub const NEEDS: &str = "needs";
pub const HELP: &str = "help";
/// What waits for an answer.
const WAITS: [&str; 2] = [NEEDS, HELP];
pub const FAILED: &str = "failed";
pub const FINISHED: &str = "finished";
pub const RESUMED: &str = "resumed";
pub const SCHEDULED: &str = "scheduled";
pub const MESSAGE: &str = "message";
pub const MODEL: &str = "model";

const ON: Place = Place::Choice(true);
const OFF: Place = Place::Choice(false);

/// Every type, in the order the page shows them.
pub const TYPES: [Type; 12] = [
    row(NEEDS, true, ON, ON, ON),
    row(HELP, true, ON, ON, ON),
    row(FAILED, true, ON, ON, ON),
    row(FINISHED, true, ON, ON, ON),
    row(RESUMED, true, ON, OFF, OFF),
    row(SCHEDULED, true, ON, ON, ON),
    row(MESSAGE, false, Place::Always, ON, ON),
    row("announce", false, Place::Always, ON, Place::Never),
    row(MODEL, false, ON, ON, ON),
    row("security", false, Place::Always, ON, Place::Never),
    row("billing", false, ON, ON, Place::Never),
    row("storage", false, ON, OFF, Place::Never),
];

/// The sounds a browser can make (web/shell/pops/sound.js); `none` makes none.
pub const SOUNDS: [&str; 6] = ["chime", "bell", "drop", "knock", "rise", "none"];
/// The app's sound until the person chooses another.
const SOUND: &str = "chime";
/// Seconds a pop-up stays, 0 until it is closed: one that waits for an answer, and any other.
const STAY: [(&str, i64); 2] = [("answer", 0), ("rest", 8)];
/// Seconds a person can choose for a pop-up that leaves by itself.
const STAY_RANGE: std::ops::RangeInclusive<i64> = 3..=600;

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
    /// type → `{"page", "popup", "phone": bool, "sound": id}`, each may be missing.
    types: Map<String, Value>,
    /// agent → `{"on": bool, "sound": id, "types": {…}}`, each may be missing.
    agents: Map<String, Value>,
    /// Seconds a pop-up stays, as [`STAY`] names them; what is missing is as shipped.
    stay: Map<String, Value>,
    /// The app's own sound.
    sound: Option<String>,
    /// Hours without pop-ups, sounds and phone notifications; `None` until the person sets them.
    quiet: Option<Quiet>,
    /// Approve works on a phone notification itself, also on a locked phone.
    lock_approve: bool,
}

/// Quiet hours, in minutes since midnight in the person's time zone. They may pass midnight.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Quiet {
    on: bool,
    from: u16,
    to: u16,
    /// What waits for an answer comes through ([`NEEDS`] and [`HELP`]).
    urgent: bool,
}

/// Quiet hours until the person sets their own: off, 22:00 to 07:00.
const QUIET: Quiet = Quiet {
    on: false,
    from: 22 * 60,
    to: 7 * 60,
    urgent: true,
};

/// `HH:MM` as minutes since midnight.
fn clock(value: &Value) -> Result<u16> {
    let minutes = value.as_str().and_then(|text| {
        let (hours, minutes) = text.split_once(':')?;
        let two = |part: &str| {
            (part.len() == 2 && part.bytes().all(|byte| byte.is_ascii_digit()))
                .then(|| part.parse::<u16>().ok())
                .flatten()
        };
        let (hours, minutes) = (two(hours)?, two(minutes)?);
        (hours < 24 && minutes < 60).then_some(hours * 60 + minutes)
    });
    match minutes {
        Some(minutes) => Ok(minutes),
        None => bail!("A time is written as 22:00"),
    }
}

impl Quiet {
    fn parse(value: &Value) -> Result<Option<Self>> {
        if value.is_null() {
            return Ok(None);
        }
        let (Some(on), Some(urgent)) = (value["on"].as_bool(), value["urgent"].as_bool()) else {
            bail!("Quiet hours hold on, from, to and urgent");
        };
        let (from, to) = (clock(&value["from"])?, clock(&value["to"])?);
        if from == to {
            bail!("Quiet hours start and end at different times");
        }
        Ok(Some(Self {
            on,
            from,
            to,
            urgent,
        }))
    }

    fn view(self) -> Value {
        let text = |at: u16| format!("{:02}:{:02}", at / 60, at % 60);
        json!({"on": self.on, "from": text(self.from), "to": text(self.to), "urgent": self.urgent})
    }

    /// Whether they hold at `minute` of the person's day.
    fn holds(self, minute: u16) -> bool {
        self.on
            && if self.from < self.to {
                (self.from..self.to).contains(&minute)
            } else {
                minute >= self.from || minute < self.to
            }
    }
}

fn sound(value: &Value) -> Result<&str> {
    match value.as_str().filter(|id| SOUNDS.contains(id)) {
        Some(id) => Ok(id),
        None => bail!("Unknown sound"),
    }
}

fn parse_stay(value: &Value) -> Result<Map<String, Value>> {
    if value.is_null() {
        return Ok(Map::new());
    }
    let Some(given) = value.as_object() else {
        bail!("stay must be an object");
    };
    for (which, seconds) in given {
        if !STAY.iter().any(|(known, _)| known == which) {
            bail!("Unknown pop-up {which:?}");
        }
        if !seconds
            .as_i64()
            .is_some_and(|seconds| seconds == 0 || STAY_RANGE.contains(&seconds))
        {
            bail!("A pop-up stays from 3 to 600 seconds, or until it is closed");
        }
    }
    Ok(given.clone())
}

/// `{"<type>": {"page"?, "popup"?, "phone"?: bool, "sound"?: id}}`, without types that say nothing.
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
            bail!("A notification type holds page, popup, phone and sound");
        };
        for (way, on) in ways {
            let place = match way.as_str() {
                "sound" => {
                    sound(on)?;
                    continue;
                }
                "page" => known.page,
                "popup" => known.popup,
                "phone" => known.phone,
                _ => bail!("A notification type holds page, popup, phone and sound"),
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
            if let Some(unknown) = choice
                .keys()
                .find(|key| !["on", "sound", "types"].contains(&key.as_str()))
            {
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
            if let Some(own) = choice.get("sound") {
                kept.insert("sound".into(), json!(sound(own)?));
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
        let app = Some(&value["sound"]).filter(|own| !own.is_null());
        Ok(Self {
            types,
            agents,
            stay: parse_stay(&value["stay"])?,
            sound: app.map(sound).transpose()?.map(str::to_owned),
            quiet: Quiet::parse(&value["quiet"])?,
            lock_approve: match &value["lock_approve"] {
                Value::Null => false,
                Value::Bool(on) => *on,
                _ => bail!("lock_approve must be true or false"),
            },
        })
    }

    #[must_use]
    pub fn view(&self) -> Value {
        json!({"types": self.types, "agents": self.agents, "stay": self.stay, "sound": self.sound,
            "quiet": self.quiet.map(Quiet::view), "lock_approve": self.lock_approve})
    }

    /// Whether a notification of type `kind` waits on the page only, at `minute` of the person's day.
    #[must_use]
    pub fn quiet(&self, kind: &str, minute: u16) -> bool {
        self.quiet
            .is_some_and(|quiet| quiet.holds(minute) && !(quiet.urgent && WAITS.contains(&kind)))
    }

    /// Whether quiet hours hold at `minute` of the person's day.
    #[must_use]
    pub fn quiet_at(&self, minute: u16) -> bool {
        self.quiet.is_some_and(|quiet| quiet.holds(minute))
    }

    /// Whether Approve may be pressed on a phone notification itself.
    #[must_use]
    pub fn lock_approve(&self) -> bool {
        self.lock_approve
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
        let place = match way {
            "page" => known.page,
            "popup" => known.popup,
            _ => known.phone,
        };
        let shipped = match place {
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

    /// Whether type `kind`, from `agent` when it comes from one, pops up in the open app. What the
    /// page does not keep never does.
    #[must_use]
    pub fn popup(&self, kind: &str, agent: Option<&str>) -> bool {
        self.page(kind, agent) && self.way(kind, agent, "popup")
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
            json!({"id": one.id, "agent": one.agent, "page": place(one.page),
                "popup": place(one.popup), "phone": place(one.phone)})
        })
        .collect()
}

/// What holds where the person chose nothing: how long a pop-up stays, the app's sound and the
/// quiet hours offered.
#[must_use]
pub fn defaults_view() -> Value {
    let stay: Map<String, Value> = STAY
        .iter()
        .map(|(which, seconds)| ((*which).to_owned(), json!(seconds)))
        .collect();
    json!({"stay": stay, "sound": SOUND, "quiet": QUIET.view()})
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
