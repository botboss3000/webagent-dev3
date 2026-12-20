//! Administrator review log: run-health records kept in one shared database
//! (`diagnostics/agent-review.db`) so reviewing an issue never reads a user's
//! database. The record is the bounded, content-free form the run view carries:
//! counts, failure kinds, tool names and message templates only.
//!
//! The log is evidence, not authority. A failed write never fails the run, and no
//! run, session or account read ever depends on it.
use crate::StorageStore;
use anyhow::Result;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::collections::HashMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Longest kept review history, in seconds (one year).
const REVIEW_RETENTION_SECONDS: i64 = 365 * 24 * 60 * 60;

/// RUN-STEP-RECORDS T9: entries each memo below keeps before it starts again empty.
const MEMO_ENTRIES: usize = 4096;

/// What this process last wrote to the review log per run (digest of everything in the
/// record except `updated_at`), and each spawned session's tree root once found. Keys carry
/// the storage root and account, so stores over other files or accounts never share an entry.
/// Evidence only: an entry can only skip writing a record equal to the one already written.
static WRITTEN: std::sync::LazyLock<std::sync::Mutex<HashMap<String, [u8; 32]>>> =
    std::sync::LazyLock::new(Default::default);
static ROOTS: std::sync::LazyLock<std::sync::Mutex<HashMap<String, String>>> =
    std::sync::LazyLock::new(Default::default);

/// A memo's entries. A poisoned memo is cleared and used again: it only skips repeat writes.
fn memo_lock<V>(
    memo: &std::sync::Mutex<HashMap<String, V>>,
) -> std::sync::MutexGuard<'_, HashMap<String, V>> {
    memo.lock().unwrap_or_else(|error| {
        memo.clear_poison();
        let mut entries = error.into_inner();
        entries.clear();
        entries
    })
}

fn memo_get<V: Clone>(memo: &std::sync::Mutex<HashMap<String, V>>, key: &str) -> Option<V> {
    memo_lock(memo).get(key).cloned()
}

fn memo_put<V>(memo: &std::sync::Mutex<HashMap<String, V>>, key: String, value: V) {
    let mut memo = memo_lock(memo);
    if memo.len() >= MEMO_ENTRIES && !memo.contains_key(&key) {
        memo.clear();
    }
    memo.insert(key, value);
}

/// The tool names a release's changed paths own: a plugin tool folder names its tool, and a
/// Rust module that declares a `TOOLS` constant owns every name in it.
async fn tools_in_paths(paths: &[String]) -> std::collections::BTreeSet<String> {
    let mut tools = std::collections::BTreeSet::new();
    for path in paths {
        let clean = path.strip_prefix("v3/").unwrap_or(path);
        if let Some(rest) = clean.split("/tools/").nth(1) {
            if let Some(name) = rest.split('/').next() {
                if !name.is_empty() && name.len() <= 40 {
                    tools.insert(name.to_owned());
                }
            }
        }
        if clean.ends_with(".rs") {
            let Ok(text) =
                tokio::fs::read_to_string(webagent_configuration::paths::checkout().join(clean))
                    .await
            else {
                continue;
            };
            let Some(at) = text.find("const TOOLS") else {
                continue;
            };
            let window = &text[at..text.len().min(at.saturating_add(600))];
            for part in window.split('"').skip(1).step_by(2) {
                let name = part.trim();
                if !name.is_empty()
                    && name.len() <= 40
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    tools.insert(name.to_owned());
                }
            }
        }
    }
    tools
}

/// A group not seen for this long is dormant: shown, ranked last, and never claimed as
/// fixed. It returns to open on any recurrence.
const DORMANT_AFTER_SECONDS: i64 = 7 * 24 * 60 * 60;

/// Longest accepted agent note. Deliberately far above what a useful explanation needs:
/// a note refused for length would cost the agent a recovery round turn, so the bound
/// only stops a runaway. Real note lengths are recorded so the limit can be tightened
/// from data.
pub const NOTE_LIMIT: usize = 32 * 1024;

/// Create the review tables once per process start and drop rows past retention.
pub async fn open_review_pool(root: &Path) -> Result<SqlitePool> {
    let directory = root.join("diagnostics");
    std::fs::create_dir_all(&directory)?;
    let pool =
        webagent_storage::pool::open_pool(&directory.join("agent-review.db"), false, false).await?;
    sqlx::raw_sql(
        "CREATE TABLE IF NOT EXISTS run_health(
             run_id TEXT PRIMARY KEY,
             user_id TEXT NOT NULL,
             session_id TEXT NOT NULL,
             root_session_id TEXT NOT NULL,
             agent_id TEXT NOT NULL DEFAULT '',
             status TEXT NOT NULL DEFAULT '',
             updated_at INTEGER NOT NULL,
             record BLOB NOT NULL);
         CREATE INDEX IF NOT EXISTS run_health_updated ON run_health(updated_at);
         CREATE INDEX IF NOT EXISTS run_health_root ON run_health(root_session_id,updated_at);
         CREATE INDEX IF NOT EXISTS run_health_user ON run_health(user_id,updated_at);
         CREATE TABLE IF NOT EXISTS review_notes(
             root_session_id TEXT NOT NULL,
             tool TEXT NOT NULL,
             class TEXT NOT NULL,
             kind TEXT NOT NULL,
             template TEXT NOT NULL,
             run_id TEXT NOT NULL,
             session_id TEXT NOT NULL,
             user_id TEXT NOT NULL,
             author_session_id TEXT NOT NULL,
             note TEXT NOT NULL,
             length INTEGER NOT NULL,
             created_at INTEGER NOT NULL,
             PRIMARY KEY(root_session_id,tool,class,kind,template));
         CREATE INDEX IF NOT EXISTS review_notes_time ON review_notes(created_at);
         CREATE TABLE IF NOT EXISTS agent_issues(
             root_session_id TEXT NOT NULL,
             title TEXT NOT NULL,
             detail TEXT NOT NULL,
             subject_session_id TEXT NOT NULL DEFAULT '',
             run_id TEXT NOT NULL DEFAULT '',
             severity TEXT NOT NULL DEFAULT 'waste',
             evidence TEXT NOT NULL,
             author_session_id TEXT NOT NULL,
             user_id TEXT NOT NULL,
             length INTEGER NOT NULL,
             created_at INTEGER NOT NULL,
             PRIMARY KEY(root_session_id,title));
         CREATE INDEX IF NOT EXISTS agent_issues_time ON agent_issues(created_at);
         CREATE TABLE IF NOT EXISTS release_effects(
             job_id TEXT PRIMARY KEY,
             root_session_id TEXT NOT NULL,
             user_id TEXT NOT NULL,
             paths TEXT NOT NULL,
             recorded_at INTEGER NOT NULL);
         CREATE INDEX IF NOT EXISTS release_effects_time ON release_effects(recorded_at);
         CREATE TABLE IF NOT EXISTS review_resolutions(
             root_session_id TEXT NOT NULL,
             subject TEXT NOT NULL,
             release_id TEXT NOT NULL,
             note TEXT NOT NULL,
             resolved_by TEXT NOT NULL,
             user_id TEXT NOT NULL,
             resolved_at INTEGER NOT NULL,
             PRIMARY KEY(root_session_id,subject));",
    )
    .execute(&pool)
    .await?;
    sqlx::query("DELETE FROM run_health WHERE updated_at<?")
        .bind(unix_now() - REVIEW_RETENTION_SECONDS)
        .execute(&pool)
        .await?;
    sqlx::query("DELETE FROM review_notes WHERE created_at<?")
        .bind(unix_now() - REVIEW_RETENTION_SECONDS)
        .execute(&pool)
        .await?;
    sqlx::query("DELETE FROM agent_issues WHERE created_at<?")
        .bind(unix_now() - REVIEW_RETENTION_SECONDS)
        .execute(&pool)
        .await?;
    sqlx::query("DELETE FROM release_effects WHERE recorded_at<?")
        .bind(unix_now() - REVIEW_RETENTION_SECONDS)
        .execute(&pool)
        .await?;
    sqlx::query("DELETE FROM review_resolutions WHERE resolved_at<?")
        .bind(unix_now() - REVIEW_RETENTION_SECONDS)
        .execute(&pool)
        .await?;
    Ok(pool)
}

impl StorageStore {
    /// Copy `run`'s health into the shared review log after a committed save.
    /// Best effort: a failure here is not a run failure and not run authority.
    pub async fn log_run_health(&self, run: &Value) {
        if !run["run_health"].is_object() {
            return;
        }
        let Some(run_id) = run["id"].as_str() else {
            return;
        };
        let session_id = run["session_id"].as_str().unwrap_or("");
        let root = self.root_session(session_id).await;
        // T9: a save that changed nothing the record carries but its time writes nothing, so
        // `updated_at` shows the record's last change. A changed record is written as before.
        let memo_key = self.memo_key(run_id);
        let content = json!([
            session_id,
            root,
            self.current_user_id(),
            run["agent_id"],
            run["status"],
            webagent_engine::output::public_run_model(run),
            run["run_health"]
        ]);
        let digest: [u8; 32] = {
            use sha2::Digest;
            sha2::Sha256::digest(serde_json::to_vec(&content).unwrap_or_default()).into()
        };
        if memo_get(&WRITTEN, &memo_key) == Some(digest) {
            return;
        }
        let updated_at = run["updated_at"].as_i64().unwrap_or(0);
        let record = json!({
            "run_id": run_id,
            "session_id": session_id,
            "root_session_id": root,
            "user_id": self.current_user_id(),
            "agent_id": run["agent_id"],
            "status": run["status"],
            "updated_at": if updated_at > 0 { updated_at } else { unix_now() },
            "model": webagent_engine::output::public_run_model(run),
            "run_health": run["run_health"]});
        let Ok(sealed) = self.seal(&record) else {
            return;
        };
        let written = sqlx::query(
            "INSERT INTO run_health(run_id,user_id,session_id,root_session_id,agent_id,status,updated_at,record)
             VALUES(?,?,?,?,?,?,?,?)
             ON CONFLICT(run_id) DO UPDATE SET
               user_id=excluded.user_id,session_id=excluded.session_id,
               root_session_id=excluded.root_session_id,agent_id=excluded.agent_id,
               status=excluded.status,updated_at=excluded.updated_at,record=excluded.record",
        )
        .bind(run_id)
        .bind(self.current_user_id())
        .bind(session_id)
        .bind(&root)
        .bind(run["agent_id"].as_str().unwrap_or(""))
        .bind(run["status"].as_str().unwrap_or(""))
        .bind(updated_at.max(1))
        .bind(&sealed)
        .execute(&self.review_pool)
        .await
        .is_ok();
        // A run that saw a released job carries its changed paths; keep them so a review
        // can tell which tools a release touched.
        if let Some(releases) = run["run_health"]["releases"].as_array() {
            for release in releases {
                let (Some(job), Some(paths)) =
                    (release["job_id"].as_str(), release["paths"].as_array())
                else {
                    continue;
                };
                let _ = sqlx::query(
                    "INSERT INTO release_effects(job_id,root_session_id,user_id,paths,recorded_at)
                     VALUES(?,?,?,?,?)
                     ON CONFLICT(job_id) DO UPDATE SET paths=excluded.paths",
                )
                .bind(job)
                .bind(&root)
                .bind(self.current_user_id())
                .bind(json!(paths).to_string())
                .bind(updated_at.max(1))
                .execute(&self.review_pool)
                .await;
            }
        }
        if written {
            memo_put(&WRITTEN, memo_key, digest);
        }
    }

    /// The memo key for `id` under this store's files and account.
    fn memo_key(&self, id: &str) -> String {
        format!(
            "{}\u{0}{}\u{0}{id}",
            self.root.display(),
            self.current_user_id()
        )
    }

    /// The session tree root recorded for `session_id`, itself when it has no spawn record.
    /// A spawn record is written once, with its new session, and never changed, so a found
    /// root is kept for the session (T9); a session without one is looked up again each time.
    async fn root_session(&self, session_id: &str) -> String {
        let memo_key = self.memo_key(session_id);
        if let Some(root) = memo_get(&ROOTS, &memo_key) {
            return root;
        }
        match self
            .get(&format!("core_spawn_origin:{session_id}"))
            .await
            .ok()
            .flatten()
            .and_then(|origin| origin["root_session_id"].as_str().map(str::to_owned))
        {
            Some(root) => {
                memo_put(&ROOTS, memo_key, root.clone());
                root
            }
            None => session_id.to_owned(),
        }
    }

    /// Decode stored review views for the administrator issues query: one session
    /// tree (`root_session_id` or the session itself), one account, or every account.
    pub async fn review_issue_views(
        &self,
        session: Option<&str>,
        user: Option<&str>,
        since: i64,
        limit: i64,
    ) -> Result<Vec<Value>> {
        let rows: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT record FROM run_health
             WHERE updated_at>=?
               AND (? IS NULL OR root_session_id=? OR session_id=?)
               AND (? IS NULL OR user_id=?)
             ORDER BY updated_at DESC LIMIT ?",
        )
        .bind(since)
        .bind(session)
        .bind(session)
        .bind(session)
        .bind(user)
        .bind(user)
        .bind(limit)
        .fetch_all(&self.review_pool)
        .await?;
        Ok(rows
            .iter()
            .filter_map(|raw| self.unseal(raw).ok())
            .filter(|view| view["run_health"].is_object())
            .collect())
    }

    /// Record an agent's own explanation of one issue group: one note per group per
    /// session tree, so a repeated request replaces it instead of multiplying rows.
    pub async fn note_issue(&self, sid: &str, run_id: &str, args: &Value) -> Result<Value> {
        let field = |name: &str| args[name].as_str().unwrap_or_default().to_owned();
        let (tool, class, kind, template) = (
            field("tool"),
            field("class"),
            field("kind"),
            field("template"),
        );
        let note = field("note");
        if tool.is_empty() || kind.is_empty() || note.trim().is_empty() {
            return Ok(json!({"status":"rejected","error_kind":"invalid_arguments",
                "output":"agent_review needs tool, kind and a nonempty note"}));
        }
        if note.len() > NOTE_LIMIT {
            return Ok(json!({"status":"rejected","error_kind":"too_large",
                "output":format!("note exceeds {NOTE_LIMIT} bytes")}));
        }
        let root = self.root_session(sid).await;
        sqlx::query(
            "INSERT INTO review_notes(root_session_id,tool,class,kind,template,run_id,session_id,
                 user_id,author_session_id,note,length,created_at)
             VALUES(?,?,?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT(root_session_id,tool,class,kind,template) DO UPDATE SET
               run_id=excluded.run_id,session_id=excluded.session_id,user_id=excluded.user_id,
               author_session_id=excluded.author_session_id,note=excluded.note,
               length=excluded.length,created_at=excluded.created_at",
        )
        .bind(&root)
        .bind(&tool)
        .bind(&class)
        .bind(&kind)
        .bind(&template)
        .bind(run_id)
        .bind(sid)
        .bind(self.current_user_id())
        .bind(sid)
        .bind(&note)
        .bind(note.len() as i64)
        .bind(unix_now())
        .execute(&self.review_pool)
        .await?;
        Ok(
            json!({"status":"success","output":{"recorded":true,"root_session_id":root,
            "length":note.len()}}),
        )
    }

    /// An issue an agent observed but no failed call produced: a sub-agent that ignored
    /// its review prompt, a workflow that wasted calls. Evidence is required and must cite
    /// a measured value, so the claim is checkable; nothing here enters the counts.
    pub async fn open_issue(&self, sid: &str, run_id: &str, args: &Value) -> Result<Value> {
        let field = |name: &str| args[name].as_str().unwrap_or_default().trim().to_owned();
        let (title, detail, evidence) = (field("title"), field("detail"), field("evidence"));
        let severity = match field("severity").as_str() {
            "blocker" => "blocker",
            "noise" => "noise",
            "" => "waste",
            "waste" => "waste",
            other => {
                return Ok(json!({"status":"rejected","error_kind":"invalid_arguments",
                    "output":format!("severity must be blocker, waste or noise, not {other}")}));
            }
        };
        if title.is_empty() || detail.is_empty() {
            return Ok(json!({"status":"rejected","error_kind":"invalid_arguments",
                "output":"agent issue needs a title and a detail"}));
        }
        if evidence.is_empty() {
            return Ok(json!({"status":"rejected","error_kind":"invalid_arguments",
                "output":"agent issue needs evidence: a measured value a reviewer can check"}));
        }
        if title.len() > 200 || evidence.len() > 500 || detail.len() > NOTE_LIMIT {
            return Ok(json!({"status":"rejected","error_kind":"too_large",
                "output":"agent issue exceeds its bounded title, evidence or detail"}));
        }
        let root = self.root_session(sid).await;
        let subject = field("subject_session_id");
        let subject = if subject.is_empty() {
            sid.to_owned()
        } else {
            subject
        };
        sqlx::query(
            "INSERT INTO agent_issues(root_session_id,title,detail,subject_session_id,run_id,
                 severity,evidence,author_session_id,user_id,length,created_at)
             VALUES(?,?,?,?,?,?,?,?,?,?,?)
             ON CONFLICT(root_session_id,title) DO UPDATE SET
               detail=excluded.detail,subject_session_id=excluded.subject_session_id,
               run_id=excluded.run_id,severity=excluded.severity,evidence=excluded.evidence,
               author_session_id=excluded.author_session_id,length=excluded.length,
               created_at=excluded.created_at",
        )
        .bind(&root)
        .bind(&title)
        .bind(&detail)
        .bind(&subject)
        .bind(run_id)
        .bind(severity)
        .bind(&evidence)
        .bind(sid)
        .bind(self.current_user_id())
        .bind(detail.len() as i64)
        .bind(unix_now())
        .execute(&self.review_pool)
        .await?;
        Ok(
            json!({"status":"success","output":{"opened":true,"root_session_id":root,
            "severity":severity,"length":detail.len()}}),
        )
    }

    /// Mark one measured group or agent issue as resolved by a release. The row stays: a
    /// recurrence after `resolved_at` is reported as reopened, which a deletion could not do.
    pub async fn resolve_issue(&self, sid: &str, args: &Value) -> Result<Value> {
        let field = |name: &str| args[name].as_str().unwrap_or_default().trim().to_owned();
        let release = field("release_id");
        if release.is_empty() {
            return Ok(json!({"status":"rejected","error_kind":"invalid_arguments",
                "output":"resolve needs the release_id or commit that addressed the issue"}));
        }
        if release.len() > 120 {
            return Ok(json!({"status":"rejected","error_kind":"too_large",
                "output":"release_id exceeds 120 characters"}));
        }
        let subject = if !field("title").is_empty() {
            format!("issue|{}", field("title"))
        } else {
            let (tool, class, kind, template) = (
                field("tool"),
                field("class"),
                field("kind"),
                field("template"),
            );
            if tool.is_empty() || kind.is_empty() || template.is_empty() {
                return Ok(json!({"status":"rejected","error_kind":"invalid_arguments",
                    "output":"resolve needs a title, or the group's tool, class, kind and template"}));
            }
            format!("group|{tool}|{class}|{kind}|{template}")
        };
        let note = field("note");
        if note.len() > NOTE_LIMIT {
            return Ok(json!({"status":"rejected","error_kind":"too_large",
                "output":"resolution note exceeds its bound"}));
        }
        let root = self.root_session(sid).await;
        sqlx::query(
            "INSERT INTO review_resolutions(root_session_id,subject,release_id,note,
                 resolved_by,user_id,resolved_at)
             VALUES(?,?,?,?,?,?,?)
             ON CONFLICT(root_session_id,subject) DO UPDATE SET
               release_id=excluded.release_id,note=excluded.note,
               resolved_by=excluded.resolved_by,resolved_at=excluded.resolved_at",
        )
        .bind(&root)
        .bind(&subject)
        .bind(&release)
        .bind(&note)
        .bind(sid)
        .bind(self.current_user_id())
        .bind(unix_now())
        .execute(&self.review_pool)
        .await?;
        Ok(
            json!({"status":"success","output":{"resolved":true,"subject":subject,
            "release_id":release}}),
        )
    }

    /// Released jobs whose changed paths a review may attribute groups to.
    pub async fn release_effects(
        &self,
        session: Option<&str>,
        user: Option<&str>,
    ) -> Result<Vec<Value>> {
        use sqlx::Row;
        let rows = sqlx::query(
            "SELECT job_id,root_session_id,user_id,paths,recorded_at
             FROM release_effects
             WHERE (? IS NULL OR root_session_id=?
                    OR root_session_id IN
                       (SELECT DISTINCT root_session_id FROM run_health WHERE session_id=?))
               AND (? IS NULL OR user_id=?)
             ORDER BY recorded_at DESC LIMIT 40",
        )
        .bind(session)
        .bind(session)
        .bind(session)
        .bind(user)
        .bind(user)
        .fetch_all(&self.review_pool)
        .await?;
        Ok(rows
            .iter()
            .map(|row| {
                let paths: String = row.get("paths");
                json!({
                    "job_id": row.get::<String,_>("job_id"),
                    "root_session_id": row.get::<String,_>("root_session_id"),
                    "user_id": row.get::<String,_>("user_id"),
                    "paths": serde_json::from_str::<Value>(&paths).unwrap_or_else(|_| json!([])),
                    "recorded_at": row.get::<i64,_>("recorded_at"),
                })
            })
            .collect())
    }

    /// Resolutions recorded for a session tree (or every account).
    async fn review_resolutions(
        &self,
        session: Option<&str>,
        user: Option<&str>,
    ) -> Result<Vec<Value>> {
        use sqlx::Row;
        let rows = sqlx::query(
            "SELECT root_session_id,subject,release_id,note,resolved_by,user_id,resolved_at
             FROM review_resolutions
             WHERE (? IS NULL OR root_session_id=?
                    OR root_session_id IN
                       (SELECT DISTINCT root_session_id FROM run_health WHERE session_id=?))
               AND (? IS NULL OR user_id=?)
             ORDER BY resolved_at DESC LIMIT 1000",
        )
        .bind(session)
        .bind(session)
        .bind(session)
        .bind(user)
        .bind(user)
        .fetch_all(&self.review_pool)
        .await?;
        Ok(rows
            .iter()
            .map(|row| {
                json!({
                    "root_session_id": row.get::<String,_>("root_session_id"),
                    "subject": row.get::<String,_>("subject"),
                    "release_id": row.get::<String,_>("release_id"),
                    "note": row.get::<String,_>("note"),
                    "resolved_by": row.get::<String,_>("resolved_by"),
                    "user_id": row.get::<String,_>("user_id"),
                    "resolved_at": row.get::<i64,_>("resolved_at"),
                })
            })
            .collect())
    }

    /// Mark each group and agent issue with its resolution, and hide the resolved ones unless
    /// asked. A group seen after its resolution is reopened: the fix did not hold.
    pub async fn annotate_resolutions(
        &self,
        view: &mut Value,
        session: Option<&str>,
        user: Option<&str>,
        include_resolved: bool,
    ) -> Result<()> {
        let resolutions = self.review_resolutions(session, user).await?;
        let index: std::collections::HashMap<&str, &Value> = resolutions
            .iter()
            .filter_map(|r| r["subject"].as_str().map(|s| (s, r)))
            .collect();
        let live = |key: String, seen: i64, item: &mut Value| {
            match index.get(key.as_str()) {
                Some(resolution) => {
                    let resolved_at = resolution["resolved_at"].as_i64().unwrap_or(0);
                    item["resolved_at"] = resolution["resolved_at"].clone();
                    item["resolved_by"] = resolution["resolved_by"].clone();
                    item["release_id"] = resolution["release_id"].clone();
                    item["status"] = json!(if seen > resolved_at {
                        "reopened"
                    } else {
                        "resolved"
                    });
                }
                None => {
                    let age = unix_now().saturating_sub(seen);
                    item["status"] = json!(if seen > 0 && age >= DORMANT_AFTER_SECONDS {
                        "dormant"
                    } else {
                        "open"
                    });
                }
            }
            item["status"] != "resolved"
        };
        if let Some(groups) = view["groups"].as_array_mut() {
            let mut kept = Vec::with_capacity(groups.len());
            for group in groups.iter_mut() {
                let key = format!(
                    "group|{}|{}|{}|{}",
                    group["tool"].as_str().unwrap_or(""),
                    group["class"].as_str().unwrap_or(""),
                    group["kind"].as_str().unwrap_or(""),
                    group["template"].as_str().unwrap_or("")
                );
                let seen = group["last_seen"].as_i64().unwrap_or(0);
                if live(key, seen, group) || include_resolved {
                    kept.push(group.clone());
                }
            }
            *groups = kept;
        }
        // A group whose tool a release touched, and which has not recurred since, is on
        // probation; after a quiet week it counts as fixed by that release.
        let effects = self
            .release_effects(session, user)
            .await
            .unwrap_or_default();
        if let Some(groups) = view["groups"].as_array_mut() {
            for group in groups.iter_mut() {
                // A quiet group is still eligible: a release may be exactly what settled it.
                if !matches!(group["status"].as_str(), Some("open" | "dormant")) {
                    continue;
                }
                let tool = group["tool"].as_str().unwrap_or("");
                let seen = group["last_seen"].as_i64().unwrap_or(0);
                let mut best: Option<(i64, String)> = None;
                for effect in &effects {
                    let at = effect["recorded_at"].as_i64().unwrap_or(0);
                    if at <= seen {
                        continue;
                    }
                    let paths: Vec<String> = effect["paths"]
                        .as_array()
                        .map(|list| {
                            list.iter()
                                .filter_map(|p| p.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default();
                    if !tools_in_paths(&paths).await.contains(tool) {
                        continue;
                    }
                    if best.as_ref().is_none_or(|(when, _)| at > *when) {
                        best = Some((at, effect["job_id"].as_str().unwrap_or("").to_owned()));
                    }
                }
                if let Some((at, job)) = best {
                    group["release_id"] = json!(job);
                    group["source"] = json!("derived");
                    group["resolved_at"] = json!(at);
                    group["status"] =
                        json!(if unix_now().saturating_sub(at) >= DORMANT_AFTER_SECONDS {
                            "resolved"
                        } else {
                            "probation"
                        });
                }
            }
            if !include_resolved {
                groups.retain(|g| g["status"] != "resolved");
            }
        }
        if let Some(issues) = view["agent_issues"].as_array_mut() {
            let mut kept = Vec::with_capacity(issues.len());
            for issue in issues.iter_mut() {
                let key = format!("issue|{}", issue["title"].as_str().unwrap_or(""));
                let seen = 0;
                if live(key, seen, issue) || include_resolved {
                    kept.push(issue.clone());
                }
            }
            *issues = kept;
        }
        Ok(())
    }

    /// Agent-opened issues for a session tree (or every account), newest first.
    pub async fn agent_issues(
        &self,
        session: Option<&str>,
        user: Option<&str>,
    ) -> Result<Vec<Value>> {
        use sqlx::Row;
        let rows = sqlx::query(
            "SELECT root_session_id,title,detail,subject_session_id,run_id,severity,evidence,
                    author_session_id,user_id,length,created_at
             FROM agent_issues
             WHERE (? IS NULL OR root_session_id=?
                    OR root_session_id IN
                       (SELECT DISTINCT root_session_id FROM run_health WHERE session_id=?))
               AND (? IS NULL OR user_id=?)
             ORDER BY created_at DESC LIMIT 500",
        )
        .bind(session)
        .bind(session)
        .bind(session)
        .bind(user)
        .bind(user)
        .fetch_all(&self.review_pool)
        .await?;
        Ok(rows
            .iter()
            .map(|row| {
                json!({
                    "root_session_id": row.get::<String,_>("root_session_id"),
                    "title": row.get::<String,_>("title"),
                    "detail": row.get::<String,_>("detail"),
                    "subject_session_id": row.get::<String,_>("subject_session_id"),
                    "run_id": row.get::<String,_>("run_id"),
                    "severity": row.get::<String,_>("severity"),
                    "evidence": row.get::<String,_>("evidence"),
                    "author_session_id": row.get::<String,_>("author_session_id"),
                    "user_id": row.get::<String,_>("user_id"),
                    "length": row.get::<i64,_>("length"),
                    "created_at": row.get::<i64,_>("created_at"),
                })
            })
            .collect())
    }

    /// Agent notes recorded for a session tree (or every account), newest first.
    pub async fn review_notes(
        &self,
        session: Option<&str>,
        user: Option<&str>,
    ) -> Result<Vec<Value>> {
        use sqlx::Row;
        let rows = sqlx::query(
            "SELECT root_session_id,tool,class,kind,template,run_id,session_id,user_id,
                    author_session_id,note,length,created_at
             FROM review_notes
             WHERE (? IS NULL OR root_session_id=?
                    OR root_session_id IN
                       (SELECT DISTINCT root_session_id FROM run_health WHERE session_id=?))
               AND (? IS NULL OR user_id=?)
             ORDER BY created_at DESC LIMIT 500",
        )
        .bind(session)
        .bind(session)
        .bind(session)
        .bind(user)
        .bind(user)
        .fetch_all(&self.review_pool)
        .await?;
        Ok(rows
            .iter()
            .map(|row| {
                json!({
                    "root_session_id": row.get::<String,_>("root_session_id"),
                    "tool": row.get::<String,_>("tool"),
                    "class": row.get::<String,_>("class"),
                    "kind": row.get::<String,_>("kind"),
                    "template": row.get::<String,_>("template"),
                    "run_id": row.get::<String,_>("run_id"),
                    "session_id": row.get::<String,_>("session_id"),
                    "user_id": row.get::<String,_>("user_id"),
                    "author_session_id": row.get::<String,_>("author_session_id"),
                    "note": row.get::<String,_>("note"),
                    "length": row.get::<i64,_>("length"),
                    "created_at": row.get::<i64,_>("created_at"),
                })
            })
            .collect())
    }
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
