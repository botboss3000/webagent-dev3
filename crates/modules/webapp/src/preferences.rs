//! Borrowed user-plane navigation repository. No pools or encryption keys are created here.
use anyhow::{anyhow, Result};
use serde_json::{json, Value};
use sqlx::SqlitePool;
pub trait RecordCodec: Sync {
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>>;
    fn unseal(&self, value: &[u8]) -> Result<Value>;
}
#[derive(Clone, Copy)]
pub enum Navigation {
    App,
    Agent,
}
impl Navigation {
    fn key(self) -> &'static str {
        match self {
            Self::App => "user_app_page_preferences:v1",
            Self::Agent => "user_agent_page_preferences:v1",
        }
    }
}
pub fn validate_pages(kind: Navigation, pages: &[String]) -> bool {
    pages.len() <= 64
        && pages.iter().any(|id| id == "config")
        && pages.iter().collect::<std::collections::HashSet<_>>().len() == pages.len()
        && pages.iter().all(|id| match kind {
            Navigation::App => [
                "config",
                "functions",
                "modules",
                "settings",
                "files",
                "users",
                "user-policies",
                "page-access",
                "models",
            ]
            .contains(&id.as_str()),
            Navigation::Agent => {
                !id.is_empty()
                    && id.len() <= 64
                    && id
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            }
        })
}
fn default_preferences() -> Value {
    json!({"page_ids":["config"],"revision":0,"configured":false})
}
/// The caller's sidebar agent order, starred agents, starred-only filter, the agents they archived
/// for themselves and the agents they ticked or unticked in the session shelf, in their own database.
const SIDEBAR_KEY: &str = "user_agent_sidebar:v1";
fn default_sidebar() -> Value {
    json!({"order":[],"starred":[],"archived":[],"shelf_shown":[],"shelf_hidden":[],"hide_unstarred":false,"revision":0,"configured":false})
}
/// Agent id lists are bounded, unique and made of id characters only.
pub fn validate_agent_ids(ids: &[String]) -> bool {
    ids.len() <= 512
        && ids.iter().collect::<std::collections::HashSet<_>>().len() == ids.len()
        && ids.iter().all(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        })
}
pub struct Repository<'a, C: RecordCodec> {
    pool: &'a SqlitePool,
    codec: &'a C,
}
impl<'a, C: RecordCodec> Repository<'a, C> {
    pub fn new(pool: &'a SqlitePool, codec: &'a C) -> Self {
        Self { pool, codec }
    }
    pub async fn read(&self, kind: Navigation) -> Result<Value> {
        let blob: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(kind.key())
            .fetch_optional(self.pool)
            .await?;
        blob.map(|bytes| self.codec.unseal(&bytes))
            .transpose()
            .map(|v| v.unwrap_or_else(default_preferences))
    }
    pub async fn save(
        &self,
        kind: Navigation,
        pages: &[String],
        expected: u64,
    ) -> Result<Option<Value>> {
        self.put_fenced(
            kind.key(),
            default_preferences(),
            expected,
            |_, revision| json!({"page_ids":pages,"revision":revision,"configured":true}),
        )
        .await
    }
    pub async fn read_sidebar(&self) -> Result<Value> {
        let blob: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(SIDEBAR_KEY)
            .fetch_optional(self.pool)
            .await?;
        blob.map(|bytes| self.codec.unseal(&bytes))
            .transpose()
            .map(|v| v.unwrap_or_else(default_sidebar))
    }
    /// Saves the sidebar when `expected` is still the stored revision; `None` on a stale save.
    /// `shelf` holds the agents ticked and unticked in the session shelf; `None` keeps the stored ones.
    pub async fn save_sidebar(
        &self,
        order: &[String],
        starred: &[String],
        archived: &[String],
        shelf: (Option<&[String]>, Option<&[String]>),
        hide_unstarred: bool,
        expected: u64,
    ) -> Result<Option<Value>> {
        self.put_fenced(SIDEBAR_KEY, default_sidebar(), expected, |stored, revision| {
            let ticks = |sent: Option<&[String]>, key: &str| match sent {
                Some(ids) => json!(ids),
                None => stored.get(key).cloned().unwrap_or_else(|| json!([])),
            };
            json!({"order":order,"starred":starred,"archived":archived,"hide_unstarred":hide_unstarred,
                "shelf_shown":ticks(shelf.0, "shelf_shown"),"shelf_hidden":ticks(shelf.1, "shelf_hidden"),
                "revision":revision,"configured":true})
        })
        .await
    }
    async fn put_fenced(
        &self,
        key: &str,
        default: Value,
        expected: u64,
        next: impl FnOnce(&Value, u64) -> Value,
    ) -> Result<Option<Value>> {
        let mut tx = self.pool.begin().await?;
        // Reserve the user-plane writer before reading the revision, including across processes.
        sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO NOTHING")
            .bind(key)
            .bind(self.codec.encode_user_record(&default)?)
            .execute(&mut *tx)
            .await?;
        let blob: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(key)
            .fetch_one(&mut *tx)
            .await?;
        let current = self.codec.unseal(&blob)?;
        if current["revision"].as_u64() != Some(expected) {
            tx.rollback().await?;
            return Ok(None);
        }
        let revision = expected
            .checked_add(1)
            .ok_or_else(|| anyhow!("Preference revision exhausted"))?;
        let saved = next(&current, revision);
        sqlx::query("UPDATE docs SET value=? WHERE key=?")
            .bind(self.codec.encode_user_record(&saved)?)
            .bind(key)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Some(saved))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Codec;
    impl RecordCodec for Codec {
        fn encode_user_record(&self, v: &Value) -> Result<Vec<u8>> {
            Ok(serde_json::to_vec(v)?)
        }
        fn unseal(&self, v: &[u8]) -> Result<Value> {
            Ok(serde_json::from_slice(v)?)
        }
    }
    #[tokio::test]
    async fn sqlite_user_planes_navigation_and_stale_writes_are_independent() {
        let root = tempfile::tempdir().unwrap();
        let options = sqlx::sqlite::SqliteConnectOptions::new()
            .filename(root.path().join("user.db"))
            .create_if_missing(true);
        let pool = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(2)
            .connect_with(options.clone())
            .await
            .unwrap();
        sqlx::query("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL)")
            .execute(&pool)
            .await
            .unwrap();
        let second = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .unwrap();
        let a = Repository::new(&pool, &Codec);
        let b = Repository::new(&second, &Codec);
        assert_eq!(
            a.read(Navigation::App).await.unwrap(),
            default_preferences()
        );
        let pages = vec!["files".into(), "config".into()];
        assert_eq!(
            a.save(Navigation::App, &pages, 0).await.unwrap().unwrap()["revision"],
            1
        );
        assert!(b
            .save(Navigation::App, &["config".into()], 0)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            b.read(Navigation::App).await.unwrap()["page_ids"],
            json!(pages)
        );
        assert_eq!(
            a.read(Navigation::Agent).await.unwrap(),
            default_preferences()
        );
        assert!(b
            .save(Navigation::Agent, &["abilities".into(), "config".into()], 0)
            .await
            .unwrap()
            .is_some());
        assert_eq!(
            a.read(Navigation::App).await.unwrap()["page_ids"],
            json!(pages)
        );
        let blob: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(Navigation::App.key())
            .fetch_one(&pool)
            .await
            .unwrap();
        sqlx::query("UPDATE docs SET value=? WHERE key=?")
            .bind(b"invalid".to_vec())
            .bind(Navigation::App.key())
            .execute(&pool)
            .await
            .unwrap();
        assert!(a.save(Navigation::App, &pages, 1).await.is_err());
        sqlx::query("UPDATE docs SET value=? WHERE key=?")
            .bind(blob)
            .bind(Navigation::App.key())
            .execute(&pool)
            .await
            .unwrap();
        assert_eq!(a.read(Navigation::App).await.unwrap()["revision"], 1);
        assert!(!validate_pages(
            Navigation::App,
            &["config".into(), "config".into()]
        ));
        assert!(!validate_pages(
            Navigation::Agent,
            &["config".into(), "../escape".into()]
        ));
    }
}
