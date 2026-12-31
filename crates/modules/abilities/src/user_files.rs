//! Caller-owned file records: names are metadata, never host filesystem paths.
use anyhow::{bail, Context, Result};
use serde_json::{json, Value};
use sqlx::{Row, SqlitePool};
use webagent_access::personal_reach::PersonalReach;
use webagent_access::storage::RecordCodec;

/// The stored file rows read per query when listing on another owner's agent (PERSONAL-REACH).
pub const OWNER_SCAN_ROWS: u32 = 200;

pub fn name(value: &str) -> Result<()> {
    if value.is_empty()
        || value.len() > 255
        || value.trim() != value
        || value
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\'))
        || matches!(value, "." | "..")
    {
        bail!("Invalid user file name");
    }
    Ok(())
}
pub fn metadata(record: &Value) -> Value {
    json!({"name":record["name"],"media_type":record["media_type"],
        "bytes":record["bytes"],"sha256":record["sha256"],"revision":record["revision"]})
}
pub struct Invocation<'a> {
    pub session_id: &'a str,
    pub run_id: &'a str,
    pub pending_id: &'a str,
    pub generation: &'a str,
    pub arguments: &'a Value,
}
pub struct Repository<'a, C: RecordCodec> {
    pool: &'a SqlitePool,
    codec: &'a C,
}
impl<'a, C: RecordCodec> Repository<'a, C> {
    /// Composition must supply the authenticated caller's private user pool.
    pub fn new(pool: &'a SqlitePool, codec: &'a C) -> Self {
        Self { pool, codec }
    }
    fn key(filename: &str) -> Result<String> {
        name(filename)?;
        use sha2::{Digest, Sha256};
        Ok(format!(
            "core_user_file:{}",
            hex::encode(Sha256::digest(filename.as_bytes()))
        ))
    }
    /// File `filename` when `reach` admits the owner whose agent saved it (PERSONAL-REACH,
    /// the record's `owner`; files saved before owners were recorded have none). A file
    /// outside the reach reads as missing.
    pub async fn read(&self, filename: &str, reach: &PersonalReach) -> Result<Option<Value>> {
        let bytes: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(Self::key(filename)?)
            .fetch_optional(self.pool)
            .await?;
        Ok(bytes
            .map(|b| self.codec.unseal(&b))
            .transpose()?
            .filter(|file| reach.admits(file["owner"].as_str())))
    }
    /// A page of the metadata of the files within `reach`, and the offset of the next page
    /// (`None` at the end). `offset` counts files within `reach`; on another owner's agent the
    /// cursor is set only when a further file in reach exists.
    pub async fn list(
        &self,
        offset: u32,
        limit: u32,
        reach: &PersonalReach,
    ) -> Result<(Vec<Value>, Option<u32>)> {
        if limit == 0 || limit > 100 {
            bail!("File list limit must be 1..100");
        }
        if reach.all() {
            let rows: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT value FROM docs WHERE substr(key,1,15)='core_user_file:' ORDER BY key LIMIT ? OFFSET ?")
                .bind(limit).bind(offset).fetch_all(self.pool).await?;
            let files = rows
                .iter()
                .map(|b| self.codec.unseal(b).map(|v| metadata(&v)))
                .collect::<Result<Vec<_>>>()?;
            let next = (files.len() == limit as usize).then_some(offset.saturating_add(limit));
            return Ok((files, next));
        }
        // `offset` counts only files within the reach, so neither a page nor its cursor tells
        // how many files of other owners lie between (PERSONAL-REACH). The stored rows are read
        // in chunks of OWNER_SCAN_ROWS; the owner is inside each sealed record.
        let (mut files, mut skipped, mut row) = (Vec::new(), 0u32, 0u32);
        loop {
            let rows: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT value FROM docs WHERE substr(key,1,15)='core_user_file:' ORDER BY key LIMIT ? OFFSET ?")
                .bind(OWNER_SCAN_ROWS).bind(row).fetch_all(self.pool).await?;
            for b in &rows {
                let file = self.codec.unseal(b)?;
                if !reach.admits(file["owner"].as_str()) {
                    continue;
                }
                if skipped < offset {
                    skipped += 1;
                    continue;
                }
                if files.len() == limit as usize {
                    return Ok((files, Some(offset.saturating_add(limit))));
                }
                files.push(metadata(&file));
            }
            if rows.len() < OWNER_SCAN_ROWS as usize {
                return Ok((files, None));
            }
            row = row.saturating_add(OWNER_SCAN_ROWS);
        }
    }
    /// File CAS and the exact invocation receipt commit together; retries cannot rewrite a newer file.
    /// A file of the same name outside `reach` is never replaced (PERSONAL-REACH).
    pub async fn save(
        &self,
        record: &Value,
        expected: u64,
        invocation: &Invocation<'_>,
        reach: &PersonalReach,
    ) -> Result<Value> {
        let filename = record["name"].as_str().context("File name required")?;
        let key = Self::key(filename)?;
        let receipt = format!(
            "receipt:core_user_file:{}",
            webagent_configuration::digest(&json!([
                invocation.session_id,
                invocation.run_id,
                invocation.pending_id
            ]))
        );
        let fingerprint = webagent_configuration::digest(&json!([record, expected]));
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE docs SET value=value WHERE key=?")
            .bind(format!("session:{}", invocation.session_id))
            .execute(&mut *tx)
            .await?;
        let prior: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(&receipt)
            .fetch_optional(&mut *tx)
            .await?;
        if let Some(prior) = prior {
            let prior = self.codec.unseal(&prior)?;
            if prior["digest"] != fingerprint {
                bail!("Invocation reused with different file input");
            }
            return Ok(prior["result"].clone());
        }
        let session: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!("session:{}", invocation.session_id))
            .fetch_optional(&mut *tx)
            .await?
            .context("Session unavailable")?;
        let session = self.codec.unseal(&session)?;
        let run: Vec<u8> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(format!("run:{}", invocation.run_id))
            .fetch_optional(&mut *tx)
            .await?
            .context("Run unavailable")?;
        let run = self.codec.unseal(&run)?;
        let pending = if run["pending"]["id"] == invocation.pending_id {
            &run["pending"]
        } else {
            run["batch"]
                .as_array()
                .and_then(|xs| {
                    xs.iter()
                        .find(|x| x["pending"]["id"] == invocation.pending_id)
                })
                .map(|x| &x["pending"])
                .unwrap_or(&Value::Null)
        };
        if session["status"] != "active"
            || run["session_id"] != invocation.session_id
            || run["id"] != invocation.run_id
            || run["generation"] != invocation.generation
            || run["status"] != "running"
            || pending["state"] != "executing"
            || pending["name"] != "save_file"
            || pending["arguments"] != *invocation.arguments
        {
            bail!("File call stopped or its execution generation changed");
        }
        if run["lease_epoch"].as_i64().unwrap_or(0) > 0 {
            let lease = sqlx::query(
                "SELECT lease_epoch,lease_owner,lease_expires_at FROM run_index WHERE id=?",
            )
            .bind(invocation.run_id)
            .fetch_optional(&mut *tx)
            .await?
            .context("Run lease unavailable")?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_secs() as i64;
            if lease.get::<i64, _>("lease_epoch") != run["lease_epoch"].as_i64().unwrap_or(-1)
                || lease.get::<Option<String>, _>("lease_owner").as_deref()
                    != run["lease_owner"].as_str()
                || lease.get::<i64, _>("lease_expires_at") < now
            {
                bail!("File run lease expired or changed");
            }
        }
        let old: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
            .bind(&key)
            .fetch_optional(&mut *tx)
            .await?;
        let old = old.map(|b| self.codec.unseal(&b)).transpose()?;
        if old
            .as_ref()
            .is_some_and(|file| !reach.admits(file["owner"].as_str()))
        {
            bail!(
                "invalid_arguments: This agent can't save under that name; save the file under \
                 another name"
            );
        }
        if old
            .as_ref()
            .and_then(|v| v["revision"].as_u64())
            .unwrap_or(0)
            != expected
        {
            bail!("User file changed; read its revision before saving");
        }
        let mut record = record.clone();
        record["revision"] = json!(expected.checked_add(1).context("File revision exhausted")?);
        let result = metadata(&record);
        for (key, value) in [
            (key, record),
            (receipt, json!({"digest":fingerprint,"result":result})),
        ] {
            sqlx::query("INSERT INTO docs(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value")
                .bind(key).bind(self.codec.seal(&value)?).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(result)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    struct Codec;
    impl RecordCodec for Codec {
        fn seal(&self, v: &Value) -> Result<Vec<u8>> {
            Ok(serde_json::to_vec(v)?)
        }
        fn unseal(&self, b: &[u8]) -> Result<Value> {
            Ok(serde_json::from_slice(b)?)
        }
        fn seal_account(&self, value: &Value) -> Result<Vec<u8>> {
            self.seal(value)
        }
        fn unseal_account(&self, value: &[u8]) -> Result<Value> {
            self.unseal(value)
        }
        fn encode_application(&self, v: &Value) -> Result<Vec<u8>> {
            self.seal(v)
        }
    }
    #[tokio::test]
    async fn private_files_fence_revisions_and_retries() {
        let a = SqlitePool::connect("sqlite::memory:").await.unwrap();
        let b = SqlitePool::connect("sqlite::memory:").await.unwrap();
        for pool in [&a, &b] {
            sqlx::query("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL)")
                .execute(pool)
                .await
                .unwrap();
        }
        let repo = Repository::new(&a, &Codec);
        let record = json!({"name":"report.txt","media_type":"text/plain","bytes":5,"data":"aGVsbG8=","sha256":"fixture"});
        let args = json!({});
        let run = json!({"id":"run","session_id":"session","status":"running","generation":"generation","pending":{"id":"pending","state":"executing","name":"save_file","arguments":args}});
        for (key, value) in [
            ("session:session", json!({"id":"session","status":"active"})),
            ("run:run", run.clone()),
        ] {
            sqlx::query("INSERT INTO docs VALUES(?,?)")
                .bind(key)
                .bind(Codec.seal(&value).unwrap())
                .execute(&a)
                .await
                .unwrap();
        }
        let invocation = Invocation {
            session_id: "session",
            run_id: "run",
            pending_id: "pending",
            generation: "generation",
            arguments: &args,
        };
        let all = PersonalReach::All;
        let first = repo.save(&record, 0, &invocation, &all).await.unwrap();
        assert_eq!(first["revision"], 1);
        assert_eq!(
            repo.save(&record, 0, &invocation, &all).await.unwrap(),
            first
        );
        let mut next = run.clone();
        next["pending"]["id"] = json!("next");
        sqlx::query("UPDATE docs SET value=? WHERE key='run:run'")
            .bind(Codec.seal(&next).unwrap())
            .execute(&a)
            .await
            .unwrap();
        let next_call = Invocation {
            pending_id: "next",
            ..invocation
        };
        assert!(repo.save(&record, 0, &next_call, &all).await.is_err());
        next["status"] = json!("stopped");
        sqlx::query("UPDATE docs SET value=? WHERE key='run:run'")
            .bind(Codec.seal(&next).unwrap())
            .execute(&a)
            .await
            .unwrap();
        assert!(repo.save(&record, 1, &next_call, &all).await.is_err());
        assert_eq!(repo.list(0, 20, &all).await.unwrap().0.len(), 1);
        assert!(Repository::new(&b, &Codec)
            .read("report.txt", &all)
            .await
            .unwrap()
            .is_none());
        for path in ["../report", "/state/secret", "a\\b", ".", ".."] {
            assert!(repo.read(path, &all).await.is_err());
        }
    }

    /// PERSONAL-REACH: a file saved through one owner's agent is invisible to another
    /// owner's agent, and its name cannot be overwritten from there; files without an owner
    /// (saved before owners were recorded) open only with the whole reach.
    #[tokio::test]
    async fn files_stay_with_the_owner_whose_agent_saved_them() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE docs(key TEXT PRIMARY KEY,value BLOB NOT NULL)")
            .execute(&pool)
            .await
            .unwrap();
        let file = |name: &str, owner: Option<&str>| {
            let mut file = json!({"name":name,"media_type":"text/plain","bytes":1,"data":"eA==",
                "sha256":"fixture","revision":1});
            if let Some(owner) = owner {
                file["owner"] = json!(owner);
            }
            file
        };
        let files = [
            file("a-bob.txt", Some("bob")),
            file("b-old.txt", None),
            file("c-carol.txt", Some("carol")),
            file("d-bob.txt", Some("bob")),
        ];
        for record in &files {
            sqlx::query("INSERT INTO docs VALUES(?,?)")
                .bind(Repository::<Codec>::key(record["name"].as_str().unwrap()).unwrap())
                .bind(Codec.seal(record).unwrap())
                .execute(&pool)
                .await
                .unwrap();
        }
        let repo = Repository::new(&pool, &Codec);
        let (all, bob) = (PersonalReach::All, PersonalReach::Owner("bob".into()));
        // Files are listed in key order (a digest of the name), so compare sorted names.
        let names = |(listed, _): (Vec<Value>, Option<u32>)| -> Vec<String> {
            let mut names: Vec<String> = listed
                .iter()
                .map(|f| f["name"].as_str().unwrap().to_owned())
                .collect();
            names.sort();
            names
        };
        assert_eq!(names(repo.list(0, 10, &all).await.unwrap()).len(), 4);
        assert_eq!(
            names(repo.list(0, 10, &bob).await.unwrap()),
            ["a-bob.txt", "d-bob.txt"]
        );
        // One file a page: each page's cursor leads to the next, and the pages hold each of
        // Bob's files once.
        let (mut seen, mut offset) = (Vec::new(), Some(0));
        while let Some(at) = offset {
            let (page, next) = repo.list(at, 1, &bob).await.unwrap();
            assert!(page.len() == 1 && seen.len() <= 2, "{seen:?}");
            seen.extend(page.iter().map(|f| f["name"].as_str().unwrap().to_owned()));
            offset = next;
        }
        seen.sort();
        assert_eq!(seen, ["a-bob.txt", "d-bob.txt"]);
        // The cursor counts only Bob's files, so it tells nothing of how many others exist.
        assert_eq!(repo.list(0, 1, &bob).await.unwrap().1, Some(1));
        assert_eq!(repo.list(1, 1, &bob).await.unwrap().1, None);
        assert_eq!(repo.list(0, 2, &bob).await.unwrap().1, None);
        assert!(repo.read("a-bob.txt", &bob).await.unwrap().is_some());
        for hidden in ["b-old.txt", "c-carol.txt"] {
            assert!(repo.read(hidden, &bob).await.unwrap().is_none(), "{hidden}");
            assert!(repo.read(hidden, &all).await.unwrap().is_some(), "{hidden}");
        }
        assert!(repo
            .list(0, 10, &PersonalReach::Owner(String::new()))
            .await
            .unwrap()
            .0
            .is_empty());
        // Bob's agent cannot replace a file it cannot see, even with the right revision.
        let args = json!({});
        let run = json!({"id":"run","session_id":"session","status":"running","generation":"g",
            "pending":{"id":"p","state":"executing","name":"save_file","arguments":args}});
        for (key, value) in [
            ("session:session", json!({"id":"session","status":"active"})),
            ("run:run", run),
        ] {
            sqlx::query("INSERT INTO docs VALUES(?,?)")
                .bind(key)
                .bind(Codec.seal(&value).unwrap())
                .execute(&pool)
                .await
                .unwrap();
        }
        let invocation = Invocation {
            session_id: "session",
            run_id: "run",
            pending_id: "p",
            generation: "g",
            arguments: &args,
        };
        let error = repo
            .save(&file("c-carol.txt", Some("bob")), 1, &invocation, &bob)
            .await
            .unwrap_err();
        assert_eq!(
            error.to_string(),
            "invalid_arguments: This agent can't save under that name; save the file under \
             another name"
        );
        assert_eq!(
            repo.read("c-carol.txt", &all).await.unwrap().unwrap()["owner"],
            "carol"
        );
        let saved = repo
            .save(&file("a-bob.txt", Some("bob")), 1, &invocation, &bob)
            .await
            .unwrap();
        assert_eq!(saved["revision"], 2);
        // Saved again on the person's own agent, the new content is hers: Bob's agent no longer
        // reaches it.
        let run = json!({"id":"run","session_id":"session","status":"running","generation":"g",
            "pending":{"id":"p2","state":"executing","name":"save_file","arguments":args}});
        sqlx::query("UPDATE docs SET value=? WHERE key='run:run'")
            .bind(Codec.seal(&run).unwrap())
            .execute(&pool)
            .await
            .unwrap();
        let again = Invocation {
            pending_id: "p2",
            ..invocation
        };
        repo.save(&file("a-bob.txt", Some("alice")), 2, &again, &all)
            .await
            .unwrap();
        assert_eq!(
            repo.read("a-bob.txt", &all).await.unwrap().unwrap()["owner"],
            "alice"
        );
        assert!(repo.read("a-bob.txt", &bob).await.unwrap().is_none());
        // Many files of another owner, more than one read chunk, change neither the page nor
        // its cursor: the cursor counts only files in reach.
        for n in 0..OWNER_SCAN_ROWS {
            let record = file(&format!("carol-{n}.txt"), Some("carol"));
            sqlx::query("INSERT INTO docs VALUES(?,?)")
                .bind(Repository::<Codec>::key(record["name"].as_str().unwrap()).unwrap())
                .bind(Codec.seal(&record).unwrap())
                .execute(&pool)
                .await
                .unwrap();
        }
        let (first, next) = repo.list(0, 10, &bob).await.unwrap();
        assert_eq!(next, None);
        // a-bob.txt is Alice's now, so d-bob.txt is all Bob's agent still reaches.
        let seen = names((first, None));
        assert_eq!(seen, ["d-bob.txt"]);
    }
}
