//! Guest creation log (`docs/guest-accounts.md`, "Creation log"): one row per new-guest attempt,
//! admitted or refused by a daily cap, in the application database.
//!
//! The daily caps count this log, so they survive restarts and deploys: admission counts and
//! records in one write transaction ([`Repository::admit_guest`]). Plain columns hold only ids,
//! the outcome, times, counts and keyed lookup values of the address, network and browser id
//! (HMAC under the installation's lookup key, `crate::address_lookup`); the detail (address,
//! location, browser, language, referrer) is sealed. Detail older than
//! `request_limits.guest_log_days` is folded into daily counts per agent and outcome, which go
//! after `guest_log_count_days` ([`Repository::prune_guest_log`]).
use crate::groups::Due;
use crate::{GuestRefusal, GuestTarget, RecordCodec, Repository, RequestLimits};
use anyhow::Result;
use axum::http::HeaderMap;
use serde_json::{json, Value};
use sqlx::Row;
use std::net::IpAddr;

/// How many entries of a group are looked at for one with detail.
const SAMPLE_LOOK: i64 = 20;

const DAY: u64 = 86_400;
/// Sign-ins one step of [`Repository::clean_up_group`] looks at.
const SIGN_INS: u32 = 200;
/// The outcome of an admitted attempt; refusals use [`GuestRefusal::label`].
pub const ADMITTED: &str = "admitted";
/// The outcome of an admitted visitor of an outside agent (docs/outside-agents/access.md, section
/// 7). A name of its own, so these guests count toward none of the other caps.
pub const ADMITTED_OUTSIDE: &str = "admitted_outside";
/// A refusal repeated within this many seconds of the last one like it (same address, browser,
/// agent and limit) raises that entry's `repeats` instead of adding a row, so a client retrying
/// past its cap grows the log by at most one row per hour.
const REPEAT_WINDOW: u64 = 3_600;
/// Rows one prune pass folds or deletes at most, so a pass stays short.
pub const PRUNE_BATCH: i64 = 500;
/// Entries one listing returns at most.
const LIST_LIMIT: u32 = 200;
/// Groups each pattern view returns at most.
const PATTERN_LIMIT: i64 = 20;

/// How a guest sign-in arrived and what it said about itself, for its log entry.
pub struct GuestAttempt<'a> {
    pub client: IpAddr,
    /// The edge proved the client address (`crate::client_source`); only then are its location
    /// headers recorded, since anyone else can send them.
    pub via_edge: bool,
    /// The browser id the attempt is counted under, when known.
    pub browser: Option<&'a str>,
    /// `app`, `widget` or `outside`.
    pub via: &'static str,
    /// The website a widget guest arrives from (its embedding origin).
    pub site: Option<&'a str>,
    pub headers: &'a HeaderMap,
}

/// A header's text, cut to `limit` bytes on a character boundary; none when absent or not text.
fn header(headers: &HeaderMap, name: &str, limit: usize) -> Option<String> {
    let text = headers.get(name)?.to_str().ok()?.trim();
    if text.is_empty() {
        return None;
    }
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Some(text[..end].to_owned())
}

/// The network an address belongs to for pattern views: IPv4 by its /24, IPv6 by its /48.
#[must_use]
pub fn network(client: IpAddr) -> String {
    match crate::client_group(client) {
        IpAddr::V4(v4) => {
            let [a, b, c, _] = v4.octets();
            format!("{a}.{b}.{c}.0/24")
        }
        IpAddr::V6(v6) => {
            let masked = u128::from(v6) & !((1u128 << 80) - 1);
            format!("{}/48", std::net::Ipv6Addr::from(masked))
        }
    }
}

impl GuestAttempt<'_> {
    /// The sealed detail of the attempt's entry.
    fn detail(&self) -> Value {
        let h = self.headers;
        let mut detail = json!({
            "address": crate::client_group(self.client).to_string(),
            "network": network(self.client),
            "via": self.via,
            "site": self.site,
            "browser_id": self.browser,
            "user_agent": header(h, "user-agent", 300),
            "platform": header(h, "sec-ch-ua-platform", 40),
            "mobile": header(h, "sec-ch-ua-mobile", 4),
            "language": header(h, "accept-language", 100),
            "referrer": header(h, "referer", 300),
            "origin": header(h, "origin", 200),
        });
        if self.via_edge {
            detail["country"] = json!(header(h, "cf-ipcountry", 8));
            detail["city"] = json!(header(h, "cf-ipcity", 80));
            detail["region"] = json!(header(h, "cf-region", 80));
            // Not sent by default: a Cloudflare request header rule may add `ip.src.asnum`.
            detail["asn"] = json!(header(h, "x-webagent-asn", 16));
        }
        detail
    }
}

/// The keyed lookup values (address group, network, browser id) of an attempt.
struct Keys {
    address: Vec<u8>,
    network: Vec<u8>,
    browser: Option<Vec<u8>>,
}

/// The admitted entries `column` = `key` has since `since` (inside the caller's transaction).
async fn admitted(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    column: &str,
    key: &[u8],
    since: i64,
) -> Result<i64> {
    // `column` is one of this module's fixed column names, never caller text.
    let sql = format!(
        "SELECT COUNT(*) FROM guest_creations WHERE {column}=? AND at>? AND outcome='{ADMITTED}'"
    );
    Ok(sqlx::query_scalar(&sql)
        .bind(key)
        .bind(since)
        .fetch_one(&mut **tx)
        .await?)
}

/// The daily caps a new guest is admitted under.
#[derive(Clone, Copy)]
enum Caps<'a> {
    /// The agent's own and the app's protections.
    App(&'a RequestLimits),
    /// The agent's number for visitors of outside agents, and nothing else: their calls come
    /// from servers, so an address or browser says nothing about the person.
    Outside(u32),
}

/// [`GuestRefusal::AgentBusy`] once `cap` visitors of outside agents came to the agent.
async fn outside_refusal(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    cap: u32,
    target: &GuestTarget,
    since: i64,
) -> Result<Option<GuestRefusal>> {
    let count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM guest_creations WHERE agent=? AND at>? AND outcome=?",
    )
    .bind(&target.agent)
    .bind(since)
    .bind(ADMITTED_OUTSIDE)
    .fetch_one(&mut **tx)
    .await?;
    Ok((count >= i64::from(cap)).then_some(GuestRefusal::AgentBusy))
}

/// The first daily cap the attempt would pass, in admission order: the agent's own, then the
/// address group, the browser id and, on an administrator's agent, the app-wide total.
async fn refusal(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    limits: &RequestLimits,
    target: &GuestTarget,
    keys: &Keys,
    since: i64,
) -> Result<Option<GuestRefusal>> {
    let agent_cap = i64::from(target.daily_cap(limits));
    let agent: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM guest_creations WHERE agent=? AND at>? AND outcome='admitted'",
    )
    .bind(&target.agent)
    .bind(since)
    .fetch_one(&mut **tx)
    .await?;
    if agent_cap == 0 || agent >= agent_cap {
        return Ok(Some(GuestRefusal::AgentBusy));
    }
    if admitted(tx, "address_key", &keys.address, since).await?
        >= i64::from(limits.guests_per_address_per_day)
    {
        return Ok(Some(GuestRefusal::Address));
    }
    if let Some(browser) = &keys.browser {
        if admitted(tx, "browser_key", browser, since).await?
            >= i64::from(limits.guests_per_browser_per_day)
        {
            return Ok(Some(GuestRefusal::Browser));
        }
    }
    if target.app_wide {
        let app: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM guest_creations WHERE app_wide=1 AND at>? \
             AND outcome='admitted'",
        )
        .bind(since)
        .fetch_one(&mut **tx)
        .await?;
        if app >= i64::from(limits.app_guests_per_day) {
            return Ok(Some(GuestRefusal::AppWide));
        }
    }
    Ok(None)
}

fn seconds(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

pub(crate) async fn schema(pool: &sqlx::SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS guest_creations(id INTEGER PRIMARY KEY AUTOINCREMENT,
           at INTEGER NOT NULL,last_at INTEGER NOT NULL,repeats INTEGER NOT NULL DEFAULT 1,
           agent TEXT NOT NULL,app_wide INTEGER NOT NULL,outcome TEXT NOT NULL,
           address_key BLOB NOT NULL,network_key BLOB NOT NULL,browser_key BLOB,user_id TEXT,
           value BLOB NOT NULL);
         CREATE INDEX IF NOT EXISTS guest_creations_at ON guest_creations(at);
         CREATE INDEX IF NOT EXISTS guest_creations_agent ON guest_creations(agent,at);
         CREATE INDEX IF NOT EXISTS guest_creations_address ON guest_creations(address_key,at);
         CREATE INDEX IF NOT EXISTS guest_creations_browser ON guest_creations(browser_key,at)
           WHERE browser_key IS NOT NULL;
         CREATE INDEX IF NOT EXISTS guest_creations_app ON guest_creations(at)
           WHERE app_wide=1 AND outcome='admitted';
         CREATE TABLE IF NOT EXISTS guest_creation_days(day INTEGER NOT NULL,agent TEXT NOT NULL,
           outcome TEXT NOT NULL,attempts INTEGER NOT NULL,PRIMARY KEY(day,agent,outcome));",
    )
    .execute(pool)
    .await?;
    Ok(())
}

/// The sealed details, which are account records.
pub(crate) async fn detail_schema(accounts: &sqlx::SqlitePool) -> Result<()> {
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS guest_details(entry INTEGER PRIMARY KEY,at INTEGER NOT NULL,
           value BLOB NOT NULL);
         CREATE INDEX IF NOT EXISTS guest_details_at ON guest_details(at);",
    )
    .execute(accounts)
    .await?;
    Ok(())
}

impl<C: RecordCodec> Repository<'_, C> {
    async fn guest_keys(&self, attempt: &GuestAttempt<'_>) -> Result<Keys> {
        // Read the key before any write transaction, so making it never waits on that lock.
        let key = self.address_lookup_key().await?;
        let lookup = |kind: &str, value: &str| {
            crate::address_lookup::lookup_with(&key, &format!("guest-{kind}:{value}"))
        };
        Ok(Keys {
            address: lookup("address", &crate::client_group(attempt.client).to_string()),
            network: lookup("network", &network(attempt.client)),
            browser: attempt.browser.map(|id| lookup("browser", id)),
        })
    }

    /// Admits one new guest for `target` under the agent's daily cap and the app's protections
    /// (per client address group, per browser id when known and, on an administrator's agent,
    /// the app-wide total), each counted over the last 24 hours of this log, and records the
    /// attempt either way, in one write transaction. Returns the admitted entry's id (for
    /// [`Self::guest_entry_created`]) or the limit that refused; a refusal counts toward no cap.
    pub async fn admit_guest(
        &self,
        limits: &RequestLimits,
        target: &GuestTarget,
        attempt: &GuestAttempt<'_>,
        now: u64,
    ) -> Result<std::result::Result<i64, GuestRefusal>> {
        self.admit(Caps::App(limits), target, attempt, now).await
    }

    /// Admits one new visitor of an outside agent, like [`Self::admit_guest`] but under `cap`
    /// for the agent alone ([`GuestTarget::outside_cap`]).
    pub async fn admit_outside_guest(
        &self,
        cap: u32,
        target: &GuestTarget,
        attempt: &GuestAttempt<'_>,
        now: u64,
    ) -> Result<std::result::Result<i64, GuestRefusal>> {
        self.admit(Caps::Outside(cap), target, attempt, now).await
    }

    async fn admit(
        &self,
        caps: Caps<'_>,
        target: &GuestTarget,
        attempt: &GuestAttempt<'_>,
        now: u64,
    ) -> Result<std::result::Result<i64, GuestRefusal>> {
        let keys = self.guest_keys(attempt).await?;
        let sealed = self.seal(&attempt.detail())?;
        // The entry itself holds no detail: that is an account record ([`Self::keep_detail`]).
        let empty = self.seal_app(&json!({}))?;
        let (now, since) = (seconds(now), seconds(now.saturating_sub(DAY)));
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        let (refusal, admitted) = match caps {
            Caps::App(limits) => {
                let refusal = refusal(&mut tx, limits, target, &keys, since).await?;
                (refusal, ADMITTED)
            }
            Caps::Outside(cap) => {
                let refusal = outside_refusal(&mut tx, cap, target, since).await?;
                (refusal, ADMITTED_OUTSIDE)
            }
        };
        let outcome = refusal.map_or(admitted, GuestRefusal::label);
        if let Some(refusal) = refusal {
            let repeated = sqlx::query(
                "UPDATE guest_creations SET repeats=repeats+1,last_at=? WHERE id=(SELECT id FROM \
                 guest_creations WHERE address_key=? AND at>? AND agent=? AND outcome=? \
                 AND browser_key IS ? AND last_at>? ORDER BY id DESC LIMIT 1)",
            )
            .bind(now)
            .bind(&keys.address)
            .bind(since)
            .bind(&target.agent)
            .bind(outcome)
            .bind(&keys.browser)
            .bind(now.saturating_sub(seconds(REPEAT_WINDOW)))
            .execute(&mut *tx)
            .await?
            .rows_affected();
            if repeated == 1 {
                tx.commit().await?;
                return Ok(Err(refusal));
            }
        }
        let id = sqlx::query(
            "INSERT INTO guest_creations(at,last_at,agent,app_wide,outcome,address_key,\
             network_key,browser_key,value) VALUES(?,?,?,?,?,?,?,?,?)",
        )
        .bind(now)
        .bind(now)
        .bind(&target.agent)
        .bind(target.app_wide)
        .bind(outcome)
        .bind(&keys.address)
        .bind(&keys.network)
        .bind(&keys.browser)
        .bind(empty)
        .execute(&mut *tx)
        .await?
        .last_insert_rowid();
        tx.commit().await?;
        // The decision stands and is counted, so a detail that cannot be written changes nothing.
        if self.keep_detail(id, now, &sealed).await.is_err() {
            tracing::warn!(
                entry = id,
                "The detail of a guest creation could not be kept"
            );
        }
        Ok(match refusal {
            Some(refusal) => Err(refusal),
            None => Ok(id),
        })
    }

    /// Stores the sealed detail (address, browser, page) of `entry`, written after the entry. A
    /// crash in between leaves an entry without detail, which still counts toward every cap.
    async fn keep_detail(&self, entry: i64, at: i64, sealed: &[u8]) -> Result<()> {
        let mut tx = self.accounts.begin_with("BEGIN IMMEDIATE").await?;
        sqlx::query("INSERT OR REPLACE INTO guest_details(entry,at,value) VALUES(?,?,?)")
            .bind(entry)
            .bind(at)
            .bind(sealed)
            .execute(&mut *tx)
            .await?;
        self.expect_work(Due::CleanUp, at + seconds(DAY)).await?;
        Ok(tx.commit().await?)
    }

    /// The detail of `entry`: its own record or, for an entry written before those existed, the
    /// value `kept` in the entry. An empty object when there is none.
    async fn detail_of(&self, entry: i64, kept: &[u8]) -> Result<Value> {
        let sealed: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT value FROM guest_details WHERE entry=?")
                .bind(entry)
                .fetch_optional(self.accounts)
                .await?;
        match sealed {
            Some(sealed) => self.unseal(&sealed),
            None => self.unseal_app(kept),
        }
    }

    /// Names the guest an admitted entry created.
    pub async fn guest_entry_created(&self, entry: i64, user_id: &str) -> Result<()> {
        sqlx::query(
            "UPDATE guest_creations SET user_id=? WHERE id=? \
             AND outcome IN ('admitted','admitted_outside')",
        )
        .bind(user_id)
        .bind(entry)
        .execute(self.app_pool)
        .await?;
        Ok(())
    }

    /// New guests `agent` admitted in the last 24 hours (its daily cap's count).
    pub async fn guests_admitted(&self, agent: &str, now: u64) -> Result<u64> {
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM guest_creations WHERE agent=? AND at>? AND outcome='admitted'",
        )
        .bind(agent)
        .bind(seconds(now.saturating_sub(DAY)))
        .fetch_one(self.app_pool)
        .await?;
        Ok(u64::try_from(count).unwrap_or(0))
    }

    /// One bounded prune pass: up to [`PRUNE_BATCH`] entries older than `detail_days` are added
    /// to their day's count (per agent and outcome, repeats included) and deleted, and up to as
    /// many daily counts older than `count_days` go. Returns the rows removed.
    pub async fn prune_guest_log(
        &self,
        detail_days: u32,
        count_days: u32,
        now: u64,
    ) -> Result<u64> {
        let cutoff = seconds(now.saturating_sub(u64::from(detail_days).saturating_mul(DAY)));
        let mut tx = self.app_pool.begin_with("BEGIN IMMEDIATE").await?;
        let rows = sqlx::query(
            "SELECT id,at,agent,outcome,repeats FROM guest_creations WHERE at<? ORDER BY at LIMIT ?",
        )
        .bind(cutoff)
        .bind(PRUNE_BATCH)
        .fetch_all(&mut *tx)
        .await?;
        for row in &rows {
            sqlx::query(
                "INSERT INTO guest_creation_days(day,agent,outcome,attempts) VALUES(?,?,?,?) \
                 ON CONFLICT(day,agent,outcome) DO UPDATE SET attempts=attempts+excluded.attempts",
            )
            .bind(row.get::<i64, _>("at").div_euclid(seconds(DAY)))
            .bind(row.get::<String, _>("agent"))
            .bind(row.get::<String, _>("outcome"))
            .bind(row.get::<i64, _>("repeats"))
            .execute(&mut *tx)
            .await?;
            sqlx::query("DELETE FROM guest_creations WHERE id=?")
                .bind(row.get::<i64, _>("id"))
                .execute(&mut *tx)
                .await?;
        }
        let last_day = seconds(now / DAY).saturating_sub(i64::from(count_days));
        let days = sqlx::query(
            "DELETE FROM guest_creation_days WHERE rowid IN \
             (SELECT rowid FROM guest_creation_days WHERE day<? LIMIT ?)",
        )
        .bind(last_day)
        .bind(PRUNE_BATCH)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        self.prune_details(cutoff).await?;
        Ok(rows.len() as u64 + days)
    }

    /// One batch of the details written before `cutoff`. By their own time, so detail whose entry
    /// is gone goes too. Returns how many went.
    async fn prune_details(&self, cutoff: i64) -> Result<u64> {
        Ok(sqlx::query(
            "DELETE FROM guest_details WHERE entry IN \
             (SELECT entry FROM guest_details WHERE at<? ORDER BY at LIMIT ?)",
        )
        .bind(cutoff)
        .bind(PRUNE_BATCH)
        .execute(self.accounts)
        .await?
        .rows_affected())
    }

    /// The clean-up of a client group's own file: ended sign-ins, and details past `detail_days`.
    pub async fn clean_up_group(&self, detail_days: u32, now: u64) -> Result<()> {
        let cutoff = seconds(now.saturating_sub(u64::from(detail_days).saturating_mul(DAY)));
        while self.prune_details(cutoff).await? > 0 {}
        let mut after = String::new();
        while let (_, Some(next)) = self.prune_ended_sign_ins(&after, SIGN_INS, now).await? {
            after = next;
        }
        Ok(())
    }

    /// The administrator's view of the log over the last `days` days: attempts per outcome
    /// (daily counts included once detail is gone), the newest `limit` entries (`refused`:
    /// refusals only) with their detail, and the networks and browser ids with more than one
    /// entry, most attempts first.
    pub async fn guest_creations(
        &self,
        days: u32,
        limit: u32,
        refused: bool,
        now: u64,
    ) -> Result<Value> {
        let since = seconds(now.saturating_sub(u64::from(days).saturating_mul(DAY)));
        let mut outcomes = serde_json::Map::new();
        for row in sqlx::query(
            "SELECT outcome,SUM(attempts) AS attempts FROM (\
               SELECT outcome,repeats AS attempts FROM guest_creations WHERE at>?1 \
               UNION ALL SELECT outcome,attempts FROM guest_creation_days WHERE day>=?1/86400) \
             GROUP BY outcome",
        )
        .bind(since)
        .fetch_all(self.app_pool)
        .await?
        {
            outcomes.insert(
                row.get::<String, _>("outcome"),
                json!(row.get::<i64, _>("attempts")),
            );
        }
        let mut entries = Vec::new();
        for row in sqlx::query(
            "SELECT id,at,last_at,repeats,agent,outcome,user_id,value FROM guest_creations \
             WHERE at>? AND (?=0 OR outcome NOT IN ('admitted','admitted_outside')) \
             ORDER BY id DESC LIMIT ?",
        )
        .bind(since)
        .bind(refused)
        .bind(i64::from(limit.clamp(1, LIST_LIMIT)))
        .fetch_all(self.app_pool)
        .await?
        {
            let id = row.get::<i64, _>("id");
            let mut entry = self.detail_of(id, &row.get::<Vec<u8>, _>("value")).await?;
            entry["id"] = json!(id);
            entry["at"] = json!(row.get::<i64, _>("at"));
            entry["last_at"] = json!(row.get::<i64, _>("last_at"));
            entry["repeats"] = json!(row.get::<i64, _>("repeats"));
            entry["agent"] = json!(row.get::<String, _>("agent"));
            entry["outcome"] = json!(row.get::<String, _>("outcome"));
            entry["user_id"] = json!(row.get::<Option<String>, _>("user_id"));
            entries.push(entry);
        }
        let networks = self.patterns("network_key", "browser_key", since).await?;
        let browsers = self.patterns("browser_key", "network_key", since).await?;
        Ok(json!({"days":days,"outcomes":outcomes,"entries":entries,
            "networks":networks,"browsers":browsers}))
    }

    /// Groups of entries sharing `column` since `since` with more than one entry, each with
    /// its counts, the distinct `other` values and its newest entry's detail.
    async fn patterns(&self, column: &str, other: &str, since: i64) -> Result<Vec<Value>> {
        // `column` and `other` are this module's fixed column names, never caller text.
        let sql = format!(
            "SELECT {column} AS place,COUNT(*) AS entries,SUM(repeats) AS attempts,\
             SUM(outcome IN ('admitted','admitted_outside')) AS admitted,COUNT(DISTINCT address_key) AS addresses,\
             COUNT(DISTINCT {other}) AS others,COUNT(DISTINCT agent) AS agents,\
             MIN(at) AS first,MAX(last_at) AS last FROM guest_creations \
             WHERE at>? AND {column} IS NOT NULL GROUP BY {column} HAVING COUNT(*)>1 \
             ORDER BY attempts DESC LIMIT ?"
        );
        let rows = sqlx::query(&sql)
            .bind(since)
            .bind(PATTERN_LIMIT)
            .fetch_all(self.app_pool)
            .await?;
        let mut groups = Vec::with_capacity(rows.len());
        for row in rows {
            let place = row.get::<Vec<u8>, _>("place");
            let sample = self.sample(column, &place, since).await?;
            let mut group = json!({
                "entries": row.get::<i64, _>("entries"),
                "attempts": row.get::<i64, _>("attempts"),
                "admitted": row.get::<i64, _>("admitted"),
                "addresses": row.get::<i64, _>("addresses"),
                "agents": row.get::<i64, _>("agents"),
                "first": row.get::<i64, _>("first"),
                "last": row.get::<i64, _>("last"),
                "sample": sample,
            });
            group[if other == "browser_key" {
                "browsers"
            } else {
                "networks"
            }] = json!(row.get::<i64, _>("others"));
            groups.push(group);
        }
        Ok(groups)
    }

    /// The detail of the newest entry of a group that has any; an empty object when none of its
    /// newest [`SAMPLE_LOOK`] entries has.
    async fn sample(&self, column: &str, place: &[u8], since: i64) -> Result<Value> {
        // `column` is one of this module's fixed column names (see [`Self::patterns`]).
        let sql = format!(
            "SELECT id,value FROM guest_creations WHERE {column}=? AND at>? ORDER BY id DESC LIMIT ?"
        );
        let entries: Vec<(i64, Vec<u8>)> = sqlx::query_as(&sql)
            .bind(place)
            .bind(since)
            .bind(SAMPLE_LOOK)
            .fetch_all(self.app_pool)
            .await?;
        for (id, kept) in entries {
            let detail = self.detail_of(id, &kept).await?;
            if detail.as_object().is_some_and(|detail| !detail.is_empty()) {
                return Ok(detail);
            }
        }
        Ok(json!({}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn networks_group_ipv4_by_24_and_ipv6_by_48() {
        assert_eq!(network(IpAddr::from([198, 51, 100, 7])), "198.51.100.0/24");
        let v6: IpAddr = "2001:db8:1:2:3::9".parse().unwrap();
        assert_eq!(network(v6), "2001:db8:1::/48");
    }

    #[test]
    fn headers_are_cut_on_character_boundaries() {
        let mut headers = HeaderMap::new();
        headers.insert("user-agent", "abcdef".parse().unwrap());
        assert_eq!(header(&headers, "user-agent", 3).as_deref(), Some("abc"));
        assert_eq!(header(&headers, "referer", 3), None);
        headers.insert(
            "accept-language",
            axum::http::HeaderValue::from_bytes("é".as_bytes()).unwrap(),
        );
        // Not visible ASCII: left out rather than guessed.
        assert_eq!(header(&headers, "accept-language", 1), None);
    }

    #[test]
    fn location_headers_are_kept_only_when_the_edge_proved_the_client() {
        let mut headers = HeaderMap::new();
        headers.insert("cf-ipcountry", "NZ".parse().unwrap());
        headers.insert("accept-language", "en-NZ".parse().unwrap());
        let attempt = |via_edge| GuestAttempt {
            client: IpAddr::from([198, 51, 100, 7]),
            via_edge,
            browser: Some("b"),
            via: "app",
            site: None,
            headers: &headers,
        };
        let proven = attempt(true).detail();
        assert_eq!(proven["country"], "NZ");
        assert_eq!(proven["language"], "en-NZ");
        assert_eq!(proven["address"], "198.51.100.7");
        let claimed = attempt(false).detail();
        assert!(claimed.get("country").is_none());
        assert_eq!(claimed["language"], "en-NZ");
    }
}
