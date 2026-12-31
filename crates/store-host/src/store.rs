//! The storage handle's own records and its foreign port impls (moved from the root, root split P2b).
use super::*;
use anyhow::Context as _;
use webagent_accounts_host::place;
use webagent_person_requests::requests;

#[allow(async_fn_in_trait)]
pub trait StoreExt: Sized {
    /// Initialize the three storage authorities, migrations and shared per-owner handles under one encryption key.
    async fn open(root: &Path) -> Result<Self>;
    /// The first part of [`Self::open`], which itself checks no agent: everything before an agent's own database is opened, so
    /// that a start can check the agents first. [`Self::open_agents`] must follow.
    async fn open_before_agents(root: &Path) -> Result<Self>;
    /// [`Self::open_before_agents`]; `move_accounts`: accounts that are still in the application
    /// database get their own file now.
    async fn open_moving(root: &Path, move_accounts: bool) -> Result<Self>;
    /// The rest of [`Self::open`]: open and update every agent that is not stopped, then every
    /// account.
    async fn open_agents(&self) -> Result<()>;
    /// Abilities seeds absent connections without overriding saved choices.
    async fn ensure_agent_connections(&self, ability_ids: &[String]) -> Result<()>;
    /// Read ability controls for the agent already selected by this handle.
    async fn agent_abilities(&self) -> Result<Value>;
    /// Preserve the shared projection used by Context's deduplication settings adapter.
    fn tool_result_overrides(metadata: &Value) -> Result<Value>;
    /// Read through the independently compiled Abilities owner with the existing scope.
    async fn agent_abilities_for(&self, agent_id: &str) -> Result<Value>;
    /// Abilities owns the original encrypted CAS/audit transaction.
    async fn save_agent_abilities(&self, value: &Value, expected_revision: u64) -> Result<()>;
    /// C7: whether the selected agent's settings opt into repository notices (plain flag).
    async fn repository_notices_opted_in(&self) -> Result<bool>;
    fn ability_controls(&self) -> webagent_abilities::controls::Repository<'_, crate::Store>;
    /// Create or revise a prompt slot through the shared validated transaction without an action receipt.
    async fn upsert_prompt_slot(
        &self,
        name: &str,
        content: &str,
        order_index: Option<i64>,
        lock: Option<bool>,
        merge_mode: Option<&str>,
        expected_revision: i64,
    ) -> Result<Value>;
    /// Reserve the agent writer, enforce revision/capacity bounds and commit slot plus optional retry receipt atomically.
    async fn upsert_prompt_slot_receipted(
        &self,
        name: &str,
        content: &str,
        order_index: Option<i64>,
        lock: Option<bool>,
        merge_mode: Option<&str>,
        expected_revision: i64,
        receipt: Option<(&str, &str)>,
    ) -> Result<Value>;
    /// The same save without a receipt, kept in history as made `via` the page or an agent tool.
    #[allow(clippy::too_many_arguments)]
    async fn upsert_prompt_slot_via(
        &self,
        name: &str,
        content: &str,
        order_index: Option<i64>,
        lock: Option<bool>,
        merge_mode: Option<&str>,
        expected_revision: i64,
        via: &str,
    ) -> Result<Value>;
    /// The save itself: optional receipt and the history's `via`.
    #[allow(clippy::too_many_arguments)]
    async fn upsert_prompt_slot_full(
        &self,
        name: &str,
        content: &str,
        order_index: Option<i64>,
        lock: Option<bool>,
        merge_mode: Option<&str>,
        expected_revision: i64,
        receipt: Option<(&str, &str)>,
        via: &str,
    ) -> Result<Value>;
    /// Delete one prompt slot through the same revision-fenced path used by native actions.
    async fn delete_prompt_slot(&self, name: &str, expected_revision: i64) -> Result<bool>;
    /// Delete only the expected slot revision and bind an optional action receipt to the same commit.
    async fn delete_prompt_slot_receipted(
        &self,
        name: &str,
        expected_revision: i64,
        receipt: Option<(&str, &str)>,
    ) -> Result<bool>;
    /// Copy and verify the legacy single database into the split authorities once.
    async fn migrate_legacy(&self, root: &Path) -> Result<()>;
    /// Write a document; run documents also update the run index in the same
    /// transaction. Every other key goes through `StoreCore::put`.
    async fn put(&self, key: &str, value: &Value) -> Result<()>;
    /// Update run lookup, redacted view and usage deltas in the same checkpoint transaction.
    async fn index_run(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        run: &Value,
    ) -> Result<()>;
    /// List bounded nonterminal run views in admission order for scheduler recovery.
    async fn active_runs(&self) -> Result<Vec<Value>>;
    /// Session `sid`'s nonterminal run views in admission order, read through the session
    /// index: other conversations' runs are not decrypted and cannot crowd this one out.
    async fn active_runs_for(&self, sid: &str) -> Result<Vec<Value>>;
    /// The account's unfinished run views in the given index statuses, admission order, no
    /// window (`waiting_approval` includes parked runs).
    async fn runs_with_status(&self, statuses: &[&str]) -> Result<Vec<Value>>;
    async fn session_runs_with_status(&self, sid: &str, statuses: &[&str]) -> Result<Vec<Value>>;
    /// Whether run `id` exists and is unfinished, from the plain index.
    async fn run_unfinished(&self, id: &str) -> Result<bool>;
    /// How many of the account's runs are live (queued, running or waiting on approval, a
    /// gate or an external job), from the run index (only parked runs' views are decrypted).
    async fn live_run_count(&self) -> Result<usize>;
    /// The account's live run count and whether `sid` has any unfinished run, from the run
    /// index (only parked runs' views are decrypted).
    async fn admission_counts(&self, sid: &str) -> Result<(usize, bool)>;
    /// List bounded recent session runs or application-wide failures using redacted stored views.
    async fn recent_runs(&self, sid: Option<&str>) -> Result<Vec<Value>>;
    /// The session's newest run view (redacted stored view), or `None`.
    async fn newest_run_view(&self, sid: &str) -> Result<Option<Value>>;
    /// This database copy's run-change value and clock; `None` before the change tables exist.
    async fn run_clock(&self) -> Result<Option<(String, i64)>>;
    /// The session's newest 100 run ids and the views of only those written after `after`.
    async fn changed_runs(
        &self,
        sid: &str,
        after: i64,
    ) -> Result<Option<webagent_engine::repository::ChangedRuns>>;
    /// Stored run views carrying a run-health record (newest first, bounded) for a session's
    /// conversation tree, or for all of this user's runs.
    async fn issue_views(&self, session: Option<&str>, since: i64) -> Result<Vec<Value>>;
    /// Grouped run-health issues (counts, kinds, tool names and templates only), with the
    /// agent notes recorded for the same session tree. Resolved groups are hidden unless
    /// `include_resolved` is set.
    async fn issues(&self, session: Option<&str>, since: i64) -> Result<Value>;
    /// The issues view for one session tree, with its resolutions applied.
    async fn issues_scoped(
        &self,
        session: Option<&str>,
        since: i64,
        include_resolved: bool,
    ) -> Result<Value>;
    async fn save_run(&self, run: &mut Value, kind: &str, payload: &Value) -> Result<()>;
    /// Allow deliberate terminal shutdown without planner availability while preserving revision fences and failed staging.
    async fn save_run_override(&self, run: &mut Value, kind: &str, payload: &Value) -> Result<()>;
    #[cfg(any(test, feature = "test-support"))]
    async fn claim_run(&self, run: &mut Value, owner: &str, generation: &str) -> Result<bool>;
    #[cfg(any(test, feature = "test-support"))]
    /// Reserve the SQLite writer before checking ownership so queue commits cannot stale the renewal snapshot.
    async fn renew_run_lease(
        &self,
        rid: &str,
        generation: &str,
        owner: &str,
        epoch: i64,
    ) -> Result<bool>;
    /// Join or renew this loop's member row; `false` while a live loop runs with another count.
    async fn beat_loop_member(
        &self,
        member: webagent_engine::partition::Member,
        owner: &str,
        state: webagent_engine::partition::MemberState,
    ) -> Result<bool>;
    /// SLOT-COUNTERS: record this loop process's slot counters in its member row (the loop's
    /// serving heartbeat runs in the engine and does not pass through this Store, so
    /// `serve_loop` calls this on its own timer). Writes only its own row (index and owner).
    async fn record_loop_counters(
        &self,
        member: webagent_engine::partition::Member,
        owner: &str,
    ) -> Result<()>;
    /// The loop count when every loop of it is live (readiness), else `None`.
    async fn loops_ready(&self) -> Result<Option<u32>>;
    /// Remove this loop's member row at the end of its drain.
    async fn leave_loop_members(
        &self,
        member: webagent_engine::partition::Member,
        owner: &str,
    ) -> Result<()>;
    #[cfg(any(test, feature = "test-support"))]
    async fn acknowledge_loop_commands(&self) -> Result<usize>;
    async fn atomic_docs_event(
        &self,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        payload: &Value,
    ) -> Result<()>;
    /// Save related documents when deliberately reviving a finished run: the terminal fence
    /// is lifted, while revision, generation and lease fences still apply.
    async fn atomic_docs_event_override(
        &self,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        payload: &Value,
    ) -> Result<()>;
    /// Admit only supported first-message events with newly prepared session records in the same transaction.
    async fn atomic_first_message(
        &self,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        payload: &Value,
        created: &Value,
    ) -> Result<()>;
    /// Commit related admission documents, public/private messages and loop commands without crossing authority planes.
    fn atomic_admission<'a>(
        &'a self,
        docs: Vec<(String, Value)>,
        sid: &'a str,
        kind: &'a str,
        payload: &'a Value,
        created: Option<&'a Value>,
        override_fence: bool,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a;
    async fn atomic_admission_body(
        &self,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        payload: &Value,
        created: Option<&Value>,
        override_fence: bool,
    ) -> Result<()>;
    fn access_repository(&self) -> webagent_access::storage::Repository<'_, crate::Store>;
    fn models_repository(&self) -> webagent_models::storage::Repository<'_, crate::Store>;
}
impl StoreExt for Store {
    /// Initialize the three storage authorities, migrations and shared per-owner handles under one encryption key.
    async fn open(root: &Path) -> Result<Self> {
        let store = Self::open_before_agents(root).await?;
        store.open_agents().await?;
        Ok(store)
    }
    async fn open_before_agents(root: &Path) -> Result<Self> {
        Self::open_moving(root, place::MOVE_AT_START).await
    }
    async fn open_moving(root: &Path, move_accounts: bool) -> Result<Self> {
        std::fs::create_dir_all(root)?;
        let codec = Codec::open(root)?;
        // A malformed file was refused by `Codec::open` above; a missing one keeps the default.
        let settings = webagent_storage::settings::read_settings(root)?;
        webagent_storage::pool::set_max_connected_users(
            webagent_storage::settings::max_connected_users(&settings)?,
        );
        // API-TASK-BOUND: every account connection is a thread. The process opens at most
        // `max_connected` account databases, each with `max_connections` connections that an
        // idle database gives up after `idle_seconds`; together both bound the thread count.
        webagent_storage::pool::set_pool_connections(webagent_storage::settings::pool_connections(
            &settings,
        )?);
        webagent_storage::pool::set_idle_seconds(webagent_storage::settings::idle_seconds(
            &settings,
        )?);
        webagent_storage::pool::set_connect_wait_ms(webagent_storage::settings::connect_wait_ms(
            &settings,
        )?);
        // HELD-WRITE-WATCH: before the first pool opens, which installs the capture hook.
        webagent_storage::held_writes::set_backtraces(
            webagent_storage::settings::held_transaction_backtraces(&settings)?,
        );
        // DICTIONARY-BOUND: bytes of loaded compression dictionaries this process keeps.
        webagent_storage::dictionary::set_budget(webagent_storage::settings::dictionary_budget(
            &settings,
        )?);
        // KEPT-COPIES: the counter-checked document cache's budget and per-record limit, given
        // to the one cache this Store family shares (made with the administrator's plane below).
        let kept_limits = (
            webagent_storage::settings::kept_budget(&settings)?,
            webagent_storage::settings::kept_record_limit(&settings)?,
        );
        // Keep the administrator's original data path during migration.
        let mut admin_state =
            UserPlane::new(open_pool(&root.join("user_data/admin/admin.db"), true, true).await?);
        admin_state
            .context_cache
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .counted_records =
            webagent_storage::cache::CountedRecords::with_limits(kept_limits.0, kept_limits.1);
        // The administrator's plane counts as a connected database and is never evicted.
        admin_state.slot = webagent_storage::pool::try_connected_slot().map(Arc::new);
        let mut user_states = HashMap::new();
        user_states.insert("admin".to_owned(), admin_state.clone());
        let shared_agent_pool = open_pool(
            &root.join("agent_data/shared_default/shared_default.db"),
            false,
            false,
        )
        .await?;
        let mut agent_states = HashMap::new();
        agent_states.insert("shared_default".to_owned(), shared_agent_pool.clone());
        let review_pool = webagent_storage_host::review::open_review_pool(root).await?;
        // Before the first look into app.db, which another program's move may hold for long.
        let starting = place::starting(root).await?;
        let app_pool = open_pool(&root.join("db/app.db"), true, false).await?;
        let accounts = place::find(root, &app_pool, &codec, starting, move_accounts).await?;
        // The Model Catalog's own database: catalog, platform roster, model keys and the
        // catalog's bridge link, sealed with its own data key and counted by the same
        // `plain_revisions` triggers app.db used to carry.
        let (models_pool, models_cipher) =
            webagent_storage::pool::open_models_pool(&root.join("db/models.db"), &codec).await?;
        // Model records left in app.db by earlier releases are dropped, not moved (fresh start,
        // user decision 2026-12-04); nothing reads them there any more. Bridge queue, pairing
        // and client records (`harness_bridge_*`) moved to db/bridge.db: clients pair again.
        sqlx::query(
            "DELETE FROM docs WHERE key GLOB 'model_selection:*' OR key GLOB 'platform_catalog:*'
                OR key GLOB 'platform_credential:*' OR key GLOB 'harness_bridge_*'
                OR key GLOB 'provider_credential:*' OR key='provider_tokens'
                OR key GLOB 'credential:*' OR key GLOB 'account_models:*'
                OR key GLOB 'model_adoption:*' OR key GLOB 'receipt:model-adoption:*'",
        )
        .execute(&app_pool)
        .await?;
        let mut store = Store(StorageStore {
            core: StoreCore {
                accounts_pool: accounts.pool,
                accounts_place: accounts.place,
                app_pool,
                models_pool,
                models_cipher,
                user_models: Arc::default(),
                pool: admin_state.pool.clone(),
                agent_pool: shared_agent_pool,
                review_pool,
                root: root.to_owned(),
                user_id: "admin".to_owned(),
                agent_id: "shared_default".to_owned(),
                user_states: Arc::new(RwLock::new(user_states)),
                agent_states: Arc::new(RwLock::new(agent_states)),
                codec,
                agent_cipher: None,
                agent_keys: AgentKeys::default(),
                agent_returns: Arc::default(),
                context_cache: admin_state.context_cache,
                context_gate: admin_state.context_gate,
                plane_use: None,
            },
        });
        sqlx::raw_sql(
            "CREATE TABLE IF NOT EXISTS prompt_slots (
                slot_name TEXT PRIMARY KEY, order_index INTEGER NOT NULL,
                locked INTEGER NOT NULL CHECK(locked IN (0,1)),
                merge_mode TEXT NOT NULL CHECK(merge_mode IN ('replace','append')),
                content BLOB NOT NULL, revision INTEGER NOT NULL CHECK(revision > 0),
                updated_at INTEGER NOT NULL);
             CREATE INDEX IF NOT EXISTS prompt_slots_order ON prompt_slots(order_index,slot_name);",
        )
        .execute(&store.agent_pool)
        .await?;
        let existing_key_table: Option<String> = sqlx::query_scalar(
            "SELECT name FROM sqlite_master WHERE type='table' AND name='agent_key_envelopes'",
        )
        .fetch_optional(&store.agent_pool)
        .await?;
        // Reopen must load the retained key before legacy/default readers encounter encrypted records.
        if existing_key_table.is_some() {
            store.initialize_agent_encryption().await?;
        }
        store.migrate_legacy(root).await?;
        store.migrate_session_metadata().await?;
        store.migrate_archived_status().await?;
        store.init_accounts().await?;
        if let Some(lock) = accounts.to_move {
            let moved =
                place::move_out(root, &store.app_pool, &store.codec, lock, &place::go_on).await?;
            store.accounts_pool = moved.pool;
            store.accounts_place = moved.place;
            // The same tables and checks, now in the new file.
            store.init_accounts().await?;
        }
        store.init_access_policy().await?;
        store.init_policy_tiers().await?;
        store.access_repository().ensure_account_ladder()?;
        store.reconcile_guest_account_levels().await?;
        store.ensure_test_accounts().await?;
        store.init_agent_tables().await?;
        store.ensure_default_agent_directory().await?;
        store.initialize_agent_encryption().await?;
        Ok(store)
    }
    async fn open_agents(&self) -> Result<()> {
        let store = self;
        // Complete the bounded authority conversion before either API or loop can serve work.
        for agent in store.open_agent_ids().await? {
            // Name the agent: a failure here stops the start.
            async {
                let view = store.for_agent(&agent).await?;
                view.import_agent_memberships().await?;
                view.migrate_mode_names().await
            }
            .await
            .with_context(|| format!("Agent {agent} could not be opened at start"))?;
        }
        webagent_engine::due::schema(&store.app_pool).await?;
        webagent_engine::balance_wait::schema(&store.app_pool).await?;
        // Website widget resume tokens: a plain index (key, owner, expiry) so expired tokens and a
        // removed account's tokens are found without decrypting every record.
        sqlx::raw_sql("CREATE TABLE IF NOT EXISTS embed_resume(key TEXT PRIMARY KEY,user_id TEXT NOT NULL,expires_at INTEGER NOT NULL);
            CREATE INDEX IF NOT EXISTS embed_resume_expiry ON embed_resume(expires_at);")
            .execute(&store.app_pool)
            .await?;
        webagent_engine::usage_ledger::schema(&store.app_pool).await?;
        webagent_usage::catalog_calls::schema(&store.app_pool).await?;
        // A loop process opens (and migrates) only the accounts it serves; the API opens every
        // account.
        let mut users = store.all_user_ids().await?;
        webagent_engine::partition::retain_owned(&mut users);
        for user in users {
            store.for_user(&user).await?;
            // Migrated; close the pool so start-up does not keep a connection per account.
            if user != "admin" {
                if let Some(state) = store.user_states.write().await.remove(&user) {
                    state.pool.close().await;
                }
            }
        }
        store
            .models_repository()
            .ensure_agent_roster_storage()
            .await?;
        Ok(())
    }
    /// Abilities seeds absent connections without overriding saved choices.
    async fn ensure_agent_connections(&self, ability_ids: &[String]) -> Result<()> {
        self.ability_controls()
            .ensure_agent_connections(ability_ids)
            .await
    }
    /// Read ability controls for the agent already selected by this handle.
    async fn agent_abilities(&self) -> Result<Value> {
        self.agent_abilities_for(&self.agent_id).await
    }
    /// Preserve the shared projection used by Context's deduplication settings adapter.
    fn tool_result_overrides(metadata: &Value) -> Result<Value> {
        webagent_abilities::controls::tool_result_overrides(metadata)
    }
    /// Read through the independently compiled Abilities owner with the existing scope.
    async fn agent_abilities_for(&self, agent_id: &str) -> Result<Value> {
        self.ability_controls().agent_abilities_for(agent_id).await
    }
    /// Abilities owns the original encrypted CAS/audit transaction.
    async fn save_agent_abilities(&self, value: &Value, expected_revision: u64) -> Result<()> {
        self.ability_controls()
            .save_agent_abilities(value, expected_revision)
            .await
    }
    /// C7: whether the selected agent's settings opt into repository notices (plain flag).
    async fn repository_notices_opted_in(&self) -> Result<bool> {
        self.ability_controls().repository_notices_opted_in().await
    }
    fn ability_controls(&self) -> webagent_abilities::controls::Repository<'_, crate::Store> {
        webagent_abilities::controls::Repository::new(
            &self.agent_pool,
            &self.agent_id,
            self.current_user_id(),
            self,
        )
    }
    /// Create or revise a prompt slot through the shared validated transaction without an action receipt.
    async fn upsert_prompt_slot(
        &self,
        name: &str,
        content: &str,
        order_index: Option<i64>,
        lock: Option<bool>,
        merge_mode: Option<&str>,
        expected_revision: i64,
    ) -> Result<Value> {
        self.upsert_prompt_slot_receipted(
            name,
            content,
            order_index,
            lock,
            merge_mode,
            expected_revision,
            None,
        )
        .await
    }
    /// Reserve the agent writer, enforce revision/capacity bounds and commit slot plus optional retry receipt atomically.
    async fn upsert_prompt_slot_receipted(
        &self,
        name: &str,
        content: &str,
        order_index: Option<i64>,
        lock: Option<bool>,
        merge_mode: Option<&str>,
        expected_revision: i64,
        receipt: Option<(&str, &str)>,
    ) -> Result<Value> {
        // A receipted save is an agent tool's (native prompt_slot_write).
        let via = if receipt.is_some() {
            "agent_tool"
        } else {
            "page"
        };
        self.upsert_prompt_slot_full(
            name,
            content,
            order_index,
            lock,
            merge_mode,
            expected_revision,
            receipt,
            via,
        )
        .await
    }
    async fn upsert_prompt_slot_via(
        &self,
        name: &str,
        content: &str,
        order_index: Option<i64>,
        lock: Option<bool>,
        merge_mode: Option<&str>,
        expected_revision: i64,
        via: &str,
    ) -> Result<Value> {
        self.upsert_prompt_slot_full(
            name,
            content,
            order_index,
            lock,
            merge_mode,
            expected_revision,
            None,
            via,
        )
        .await
    }
    async fn upsert_prompt_slot_full(
        &self,
        name: &str,
        content: &str,
        order_index: Option<i64>,
        lock: Option<bool>,
        merge_mode: Option<&str>,
        expected_revision: i64,
        receipt: Option<(&str, &str)>,
        via: &str,
    ) -> Result<Value> {
        StorageStore::validate_prompt_slot_name(name)?;
        if content.len() > PROMPT_SLOT_CONTENT_MAX {
            return Err(anyhow!("Prompt slot content exceeds limit"));
        }
        if expected_revision < 0 {
            return Err(anyhow!("Invalid prompt slot revision"));
        }
        if order_index.is_some_and(|value| !(0..=1_000_000).contains(&value)) {
            return Err(anyhow!("Invalid prompt slot order"));
        }
        if merge_mode.is_some_and(|value| value != "replace" && value != "append") {
            return Err(anyhow!("Invalid prompt slot merge mode"));
        }
        let mut tx = self.agent_pool.begin().await?;
        // Reserve the writer before capacity reads; concurrent creates cannot
        // both pass the count and assembled-size checks.
        sqlx::query("UPDATE agent_prompts SET revision=revision WHERE 0")
            .execute(&mut *tx)
            .await?;
        if let Some((key, hash)) = receipt {
            if let Some(record) = self.action_agent_receipt_tx(&mut tx, key).await? {
                if record["arguments_digest"] != hash {
                    return Err(anyhow!("Action receipt input conflict"));
                }
                return Ok(record["result"]["output"]["slot"].clone());
            }
        }
        let rows = sqlx::query(
            "SELECT slot_name,order_index,lock AS locked,merge_mode,content,revision,updated_at
             FROM agent_prompts WHERE agent_id=?",
        )
        .bind(&self.agent_id)
        .fetch_all(&mut *tx)
        .await?;
        let existing = rows
            .iter()
            .find(|row| row.get::<String, _>("slot_name") == name);
        match (existing, expected_revision) {
            (None, 0) => {}
            (None, _) => return Err(anyhow!("Prompt slot not found")),
            (Some(row), revision) if revision > 0 && row.get::<i64, _>("revision") == revision => {}
            _ => return Err(anyhow!("Prompt slot revision mismatch")),
        }
        if existing.is_none() && rows.len() >= PROMPT_SLOT_COUNT_MAX {
            return Err(anyhow!("Prompt slot count exceeds limit"));
        }
        let mut total = content.len();
        for row in &rows {
            if row.get::<String, _>("slot_name") == name {
                continue;
            }
            let old = self.prompt_slot_from_row(row)?;
            let length = old["content"].as_str().unwrap().len();
            if length > PROMPT_SLOT_CONTENT_MAX {
                return Err(anyhow!("Prompt slot content exceeds limit"));
            }
            total = total
                .checked_add(length)
                .ok_or_else(|| anyhow!("Prompt slot content total exceeds limit"))?;
        }
        if total > PROMPT_SLOT_TOTAL_MAX {
            return Err(anyhow!("Prompt slot content total exceeds limit"));
        }
        let order = match order_index {
            Some(order) => order,
            None => match existing {
                Some(row) => row.get::<i64, _>("order_index"),
                None => rows
                    .iter()
                    .map(|row| row.get::<i64, _>("order_index"))
                    .max()
                    .unwrap_or(0)
                    .checked_add(10)
                    .ok_or_else(|| anyhow!("Prompt slot order exceeds limit"))?,
            },
        };
        if !(0..=1_000_000).contains(&order) {
            return Err(anyhow!("Invalid prompt slot order"));
        }
        let locked = lock
            .or_else(|| existing.map(|row| row.get::<i64, _>("locked") != 0))
            .unwrap_or(false);
        let mode = merge_mode
            .map(str::to_owned)
            .or_else(|| existing.map(|row| row.get::<String, _>("merge_mode")))
            .unwrap_or_else(|| "replace".to_owned());
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .as_secs() as i64;
        let sealed = self.seal_agent(&json!(content))?;
        let revision = expected_revision
            .checked_add(1)
            .ok_or_else(|| anyhow!("Invalid prompt slot revision"))?;
        // Every saved text is kept for compare and restore (a receipted save is an agent tool's).
        webagent_storage_host::prompt_versions::record(
            &mut tx,
            &self.agent_id,
            name,
            existing.map(|row| {
                (
                    row.get::<i64, _>("revision"),
                    row.get::<Vec<u8>, _>("content"),
                )
            }),
            revision,
            &sealed,
            self.current_user_id(),
            via,
            now,
        )
        .await?;
        if existing.is_some() {
            let changed = sqlx::query(
                "UPDATE agent_prompts SET order_index=?,lock=?,merge_mode=?,content=?,revision=?,updated_at=?
                 WHERE agent_id=? AND slot_name=? AND revision=?",
            )
            .bind(order).bind(locked as i64).bind(&mode).bind(sealed)
            .bind(revision).bind(now).bind(&self.agent_id).bind(name).bind(expected_revision)
            .execute(&mut *tx).await?.rows_affected();
            if changed != 1 {
                return Err(anyhow!("Prompt slot revision mismatch"));
            }
        } else {
            sqlx::query(
                "INSERT INTO agent_prompts(id,agent_id,slot_name,order_index,lock,merge_mode,content,revision,updated_at)
                 VALUES(?,?,?,?,?,?,?,?,?)",
            )
            .bind(format!("{}:{name}",self.agent_id)).bind(&self.agent_id).bind(name).bind(order).bind(locked as i64).bind(&mode).bind(sealed)
            .bind(revision).bind(now).execute(&mut *tx).await?;
        }
        let slot = json!({"slot_name":name,"order_index":order,"lock":locked,
            "merge_mode":mode,"content":content,"revision":revision,"updated_at":now});
        if let Some((key, hash)) = receipt {
            self.action_agent_receipt_write(
                &mut tx,
                key,
                hash,
                &json!({"status":"success","output":{"slot":slot}}),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(slot)
    }
    /// Delete one prompt slot through the same revision-fenced path used by native actions.
    async fn delete_prompt_slot(&self, name: &str, expected_revision: i64) -> Result<bool> {
        self.delete_prompt_slot_receipted(name, expected_revision, None)
            .await
    }
    /// Delete only the expected slot revision and bind an optional action receipt to the same commit.
    async fn delete_prompt_slot_receipted(
        &self,
        name: &str,
        expected_revision: i64,
        receipt: Option<(&str, &str)>,
    ) -> Result<bool> {
        StorageStore::validate_prompt_slot_name(name)?;
        if expected_revision <= 0 {
            return Err(anyhow!("Invalid prompt slot revision"));
        }
        let mut tx = self.agent_pool.begin().await?;
        sqlx::query("UPDATE agent_prompts SET revision=revision WHERE 0")
            .execute(&mut *tx)
            .await?;
        if let Some((key, hash)) = receipt {
            if let Some(record) = self.action_agent_receipt_tx(&mut tx, key).await? {
                if record["arguments_digest"] != hash {
                    return Err(anyhow!("Action receipt input conflict"));
                }
                return Ok(record["result"]["output"]["deleted"] == true);
            }
        }
        let actual: Option<(i64, Vec<u8>)> = sqlx::query_as(
            "SELECT revision, content FROM agent_prompts WHERE agent_id=? AND slot_name=?",
        )
        .bind(&self.agent_id)
        .bind(name)
        .fetch_optional(&mut *tx)
        .await?;
        match actual {
            None => return Err(anyhow!("Prompt slot not found")),
            Some((revision, _)) if revision != expected_revision => {
                return Err(anyhow!("Prompt slot revision mismatch"));
            }
            // The removed text stays restorable: kept as a version when none holds it yet.
            Some((revision, content)) => {
                webagent_storage_host::prompt_versions::keep(
                    &mut tx,
                    &self.agent_id,
                    name,
                    revision,
                    &content,
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)?
                        .as_secs() as i64,
                )
                .await?;
            }
        }
        let changed = sqlx::query(
            "DELETE FROM agent_prompts WHERE agent_id=? AND slot_name=? AND revision=?",
        )
        .bind(&self.agent_id)
        .bind(name)
        .bind(expected_revision)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if changed != 1 {
            return Err(anyhow!("Prompt slot revision mismatch"));
        }
        if let Some((key, hash)) = receipt {
            self.action_agent_receipt_write(
                &mut tx,
                key,
                hash,
                &json!({"status":"success","output":{"deleted":true,"slot_name":name}}),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(true)
    }
    /// Copy and verify the legacy single database into the split authorities once.
    async fn migrate_legacy(&self, root: &Path) -> Result<()> {
        webagent_storage::migration::migrate_legacy_split(
            root,
            self.planes(),
            self,
            self.accounts_place.cipher.is_some(),
        )
        .await
    }
    /// Write a document; run documents also update the run index in the same
    /// transaction. Every other key goes through `StoreCore::put`.
    async fn put(&self, key: &str, value: &Value) -> Result<()> {
        if !key.starts_with("run:") {
            return self.core.put(key, value).await;
        }
        self.validate_agent_doc_key(key)?;
        let mut tx = self.pool_for(key).begin().await?;
        let sid = value["session_id"]
            .as_str()
            .ok_or_else(|| anyhow!("Run has no session"))?;
        self.require_active_session(&mut tx, sid).await?;
        self.write_document(&mut tx, key, value).await?;
        self.index_run(&mut tx, value).await?;
        tx.commit().await?;
        self.invalidate_document(key);
        Ok(())
    }
    /// Update run lookup, redacted view and usage deltas in the same checkpoint transaction.
    async fn index_run(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        run: &Value,
    ) -> Result<()> {
        self.engine_repository().index_run(tx, run).await
    }
    /// List bounded nonterminal run views in admission order for scheduler recovery.
    async fn active_runs(&self) -> Result<Vec<Value>> {
        self.engine_repository().active_runs().await
    }
    /// Session `sid`'s nonterminal run views in admission order, read through the session
    /// index: other conversations' runs are not decrypted and cannot crowd this one out.
    async fn active_runs_for(&self, sid: &str) -> Result<Vec<Value>> {
        self.engine_repository().active_runs_for(sid).await
    }
    async fn runs_with_status(&self, statuses: &[&str]) -> Result<Vec<Value>> {
        self.engine_repository().runs_with_status(statuses).await
    }
    async fn session_runs_with_status(&self, sid: &str, statuses: &[&str]) -> Result<Vec<Value>> {
        self.engine_repository()
            .session_runs_with_status(sid, statuses)
            .await
    }
    async fn run_unfinished(&self, id: &str) -> Result<bool> {
        self.engine_repository().run_unfinished(id).await
    }
    async fn live_run_count(&self) -> Result<usize> {
        self.engine_repository().live_run_count().await
    }
    /// The account's live run count and whether `sid` has any unfinished run, from the run
    /// index (only parked runs' views are decrypted).
    async fn admission_counts(&self, sid: &str) -> Result<(usize, bool)> {
        self.engine_repository().admission_counts(sid).await
    }
    /// List bounded recent session runs or application-wide failures using redacted stored views.
    async fn recent_runs(&self, sid: Option<&str>) -> Result<Vec<Value>> {
        self.engine_repository().recent_runs(sid).await
    }
    /// The session's newest run view (redacted stored view), or `None`.
    async fn newest_run_view(&self, sid: &str) -> Result<Option<Value>> {
        self.engine_repository().newest_run_view(sid).await
    }
    /// This database copy's run-change value and clock; `None` before the change tables exist.
    async fn run_clock(&self) -> Result<Option<(String, i64)>> {
        self.engine_repository().run_clock().await
    }
    /// The session's newest 100 run ids and the views of only those written after `after`.
    async fn changed_runs(
        &self,
        sid: &str,
        after: i64,
    ) -> Result<Option<webagent_engine::repository::ChangedRuns>> {
        self.engine_repository().changed_runs(sid, after).await
    }
    /// Stored run views carrying a run-health record (newest first, bounded) for a session's
    /// conversation tree, or for all of this user's runs.
    async fn issue_views(&self, session: Option<&str>, since: i64) -> Result<Vec<Value>> {
        self.engine_repository()
            .health_views(session, since, 500)
            .await
    }
    /// Grouped run-health issues (counts, kinds, tool names and templates only), with the
    /// agent notes recorded for the same session tree. Resolved groups are hidden unless
    /// `include_resolved` is set.
    async fn issues(&self, session: Option<&str>, since: i64) -> Result<Value> {
        self.issues_scoped(session, since, false).await
    }

    /// The issues view for one session tree, with its resolutions applied.
    async fn issues_scoped(
        &self,
        session: Option<&str>,
        since: i64,
        include_resolved: bool,
    ) -> Result<Value> {
        let mut view =
            webagent_engine::runtime::health::aggregate(&self.issue_views(session, since).await?);
        view["notes"] = json!(self.review_notes(session, None).await.unwrap_or_default());
        view["agent_issues"] = json!(self.agent_issues(session, None).await.unwrap_or_default());
        self.annotate_resolutions(&mut view, session, None, include_resolved)
            .await?;
        Ok(view)
    }
    // Save one checkpoint only if the caller still has the revision and, for
    // loop execution, the live lease it read. The override below is reserved
    // for deliberate recovery or access shutdown and still checks revision.
    async fn save_run(&self, run: &mut Value, kind: &str, payload: &Value) -> Result<()> {
        let filing = failure_to_file(run);
        let saved = self.engine_repository().save_run(run, kind, payload).await;
        failure_filed(run, filing, saved.is_ok());
        saved
    }
    /// Allow deliberate terminal shutdown without planner availability while preserving revision fences and failed staging.
    async fn save_run_override(&self, run: &mut Value, kind: &str, payload: &Value) -> Result<()> {
        let filing = failure_to_file(run);
        let saved = self
            .engine_repository()
            .save_run_override(run, kind, payload)
            .await;
        failure_filed(run, filing, saved.is_ok());
        saved
    }
    // Take temporary ownership of queued work in one transaction. A new
    // generation, lease epoch, and revision fence out a previous loop worker.
    #[cfg(any(test, feature = "test-support"))]
    async fn claim_run(&self, run: &mut Value, owner: &str, generation: &str) -> Result<bool> {
        self.engine_repository()
            .claim_run(run, owner, generation)
            .await
    }
    #[cfg(any(test, feature = "test-support"))]
    /// Reserve the SQLite writer before checking ownership so queue commits cannot stale the renewal snapshot.
    async fn renew_run_lease(
        &self,
        rid: &str,
        generation: &str,
        owner: &str,
        epoch: i64,
    ) -> Result<bool> {
        self.engine_repository()
            .renew_run_lease(rid, generation, owner, epoch)
            .await
    }
    /// Join or renew this loop's member row; `false` while a live loop runs with another count.
    async fn beat_loop_member(
        &self,
        member: webagent_engine::partition::Member,
        owner: &str,
        state: webagent_engine::partition::MemberState,
    ) -> Result<bool> {
        let joined = self
            .engine_repository()
            .beat_loop_member(member, owner, state)
            .await?;
        // A starting member records the storage values it runs with, for the administrator's
        // Capacity answer (the API cannot see another process's). Best effort: a failure only
        // leaves that report empty.
        if joined && state == webagent_engine::partition::MemberState::Starting {
            let written = sqlx::query("UPDATE loop_members SET settings=? WHERE idx=? AND owner=?")
                .bind(webagent_storage::pool::in_force().to_string())
                .bind(member.index)
                .bind(owner)
                .execute(&self.app_pool)
                .await;
            if let Err(error) = written {
                tracing::warn!(%error, "Loop member storage values not recorded");
            }
            // DISPATCH-TOTALS: rows of processes gone for 30 days, once per process start.
            let pruned = sqlx::query(
                "DELETE FROM dispatch_work_totals WHERE updated_at<unixepoch()-2592000",
            )
            .execute(&self.app_pool)
            .await;
            if let Err(error) = pruned {
                tracing::warn!(%error, "Old dispatch_work totals not pruned");
            }
        }
        Ok(joined)
    }
    /// SLOT-COUNTERS: record this loop process's slot counters in its member row (the loop's
    /// serving heartbeat runs in the engine and does not pass through this Store, so
    /// `serve_loop` calls this on its own timer). Writes only its own row (index and owner).
    async fn record_loop_counters(
        &self,
        member: webagent_engine::partition::Member,
        owner: &str,
    ) -> Result<()> {
        // LOOP-CPU step counters ride in the same row, as `steps` (no extra statement).
        let mut counters = webagent_storage::pool::counters();
        // KEPT-COPIES: the limits this process's cache keeps to, beside its counters.
        let (budget, record_limit) = self.kept_copy_limits();
        counters["kept_copies"]["budget_bytes"] = json!(budget);
        counters["kept_copies"]["record_limit_bytes"] = json!(record_limit);
        counters["steps"] = webagent_engine::runtime::step_counters::snapshot();
        // HELD-WRITE timer setting and counts (diagnostics; all zero while it is off).
        counters["held_writes"] = webagent_engine::runtime::held_write::snapshot();
        // P1: fallback full visits of accounts found idle, and the work they found anyway.
        counters["dispatch_work"] = webagent_engine::runtime::scheduler::dispatch_work_snapshot();
        // LONG-RUN S1: this loop's exclusive gate holds by call site (claim, step top, dispatch,
        // tool authorization, ...): counts and microseconds only, the 40 with the most wait,
        // read here when the row is written (the gate already records them; no new lock).
        // Account-locks R1: waits of side-by-side steps per part (line, permit, gate, stripes)
        // and the most permits in use at once; all zero at step parallelism 1. Side-by-side
        // holds overlap, so the sites' summed hold time can exceed the clock time.
        let (part_waits, permits_high) = webagent_gate::step_waits();
        counters["gate_steps"] = json!({"line_wait_us": part_waits[0],
            "permit_wait_us": part_waits[1], "gate_wait_us": part_waits[2],
            "stripes_wait_us": part_waits[3], "permits_high": permits_high});
        let mut sites = webagent_gate::sites();
        sites.sort_by_key(|site| std::cmp::Reverse(site.2.wait_us));
        counters["gate_sites"] = sites
            .into_iter()
            .take(40)
            .map(|(file, line, counts)| {
                json!({"site": format!("{file}:{line}"), "count": counts.count,
                    "wait_us": counts.wait_us, "max_wait_us": counts.max_wait_us,
                    "hold_us": counts.hold_us, "max_hold_us": counts.max_hold_us})
            })
            .collect();
        // MEMORY-BOUND: this loop container's memory and this process's allocator figures (read
        // at most once a minute: they take each arena's lock), for the Capacity page and the
        // API's memory watch, which judges only a row younger than a minute.
        counters["memory"] = tokio::task::spawn_blocking(|| {
            webagent_system::memory::report(
                webagent_system::memory::container(),
                webagent_system::memory::allocator_every(std::time::Duration::from_secs(60)),
                webagent_host_core::now(),
            )
        })
        .await
        .unwrap_or(Value::Null);
        sqlx::query("UPDATE loop_members SET counters=? WHERE idx=? AND owner=?")
            .bind(counters.to_string())
            .bind(member.index)
            .bind(owner)
            .execute(&self.app_pool)
            .await?;
        // DISPATCH-TOTALS: this process's dispatch_work counters also go to a row of its own that
        // outlives it (kept 30 days), so a gate can sum them across loop restarts.
        sqlx::query(
            "INSERT INTO dispatch_work_totals(owner,idx,started_at,updated_at,totals)
            VALUES(?1,?2,unixepoch(),unixepoch(),?3)
            ON CONFLICT(owner) DO UPDATE SET updated_at=excluded.updated_at,totals=excluded.totals",
        )
        .bind(owner)
        .bind(member.index)
        .bind(counters["dispatch_work"].to_string())
        .execute(&self.app_pool)
        .await?;
        Ok(())
    }
    /// The loop count when every loop of it is live (readiness), else `None`.
    async fn loops_ready(&self) -> Result<Option<u32>> {
        self.engine_repository().loops_ready().await
    }
    /// Remove this loop's member row at the end of its drain.
    async fn leave_loop_members(
        &self,
        member: webagent_engine::partition::Member,
        owner: &str,
    ) -> Result<()> {
        self.engine_repository()
            .leave_loop_members(member, owner)
            .await
    }
    // Validate and mark accepted commands as seen. The queued run remains the
    // authority for execution, so acknowledging a command does not erase work.
    #[cfg(any(test, feature = "test-support"))]
    async fn acknowledge_loop_commands(&self) -> Result<usize> {
        self.engine_repository().acknowledge_loop_commands().await
    }
    // Save related documents and their event together. For message admission,
    // this includes the queued run and retry receipt: either all exist or none do.
    async fn atomic_docs_event(
        &self,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        payload: &Value,
    ) -> Result<()> {
        self.atomic_admission(docs, sid, kind, payload, None, false)
            .await
    }
    /// Save related documents when deliberately reviving a finished run: the terminal fence
    /// is lifted, while revision, generation and lease fences still apply.
    async fn atomic_docs_event_override(
        &self,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        payload: &Value,
    ) -> Result<()> {
        self.atomic_admission(docs, sid, kind, payload, None, true)
            .await
    }
    /// Admit only supported first-message events with newly prepared session records in the same transaction.
    async fn atomic_first_message(
        &self,
        docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        payload: &Value,
        created: &Value,
    ) -> Result<()> {
        if !matches!(kind, "message" | "manager_submission" | "human_message") || sid.is_empty() {
            return Err(anyhow!("Invalid first-message admission"));
        }
        self.atomic_admission(docs, sid, kind, payload, Some(created), false)
            .await
    }
    /// Commit related admission documents, public/private messages and loop commands without crossing authority planes.
    fn atomic_admission<'a>(
        &'a self,
        docs: Vec<(String, Value)>,
        sid: &'a str,
        kind: &'a str,
        payload: &'a Value,
        created: Option<&'a Value>,
        override_fence: bool,
    ) -> impl std::future::Future<Output = Result<()>> + Send + 'a {
        webagent_boundary::future(self.atomic_admission_body(
            docs,
            sid,
            kind,
            payload,
            created,
            override_fence,
        ))
    }
    async fn atomic_admission_body(
        &self,
        mut docs: Vec<(String, Value)>,
        sid: &str,
        kind: &str,
        payload: &Value,
        created: Option<&Value>,
        override_fence: bool,
    ) -> Result<()> {
        // The person's answer to a form of an outside agent's run: the new run goes on for it.
        let form = docs
            .iter()
            .find_map(|(_, document)| requests::answered_form(document));
        if let Some(row) = &form {
            let mut tx = self.pool.begin().await?;
            let outside = requests::outside_of(&mut tx, self, row).await?;
            tx.commit().await?;
            if let Some(outside) = outside {
                for (key, record) in &mut docs {
                    if key.starts_with("run:") {
                        record["outside"] = outside.clone();
                    } else if key.starts_with("manager_review:") {
                        record["run"]["outside"] = outside.clone();
                    }
                }
            }
        }
        if matches!(kind, "message" | "manager_submission") && payload["role"] == "user" {
            if let Some((_, run)) = docs.iter().find(|(key, _)| key.starts_with("run:")) {
                self.reserve_requester_run(run).await?;
            } else if let Some((_, review)) = docs
                .iter()
                .find(|(key, _)| key.starts_with("manager_review:"))
            {
                self.reserve_requester_run(&review["run"]).await?;
            }
        }
        let destination = if sid.is_empty() {
            &self.app_pool
        } else {
            &self.pool
        };
        if docs
            .iter()
            .any(|(key, _)| !std::ptr::eq(self.pool_for(key), destination))
        {
            return Err(anyhow!("Atomic documents cross storage authorities"));
        }
        let mut touched = docs.iter().map(|(key, _)| key.clone()).collect::<Vec<_>>();
        if kind == "message" && payload["role"] == "user" {
            touched.push(format!("session:{sid}"));
        }
        let touches_session = touched.iter().any(|key| key.starts_with("session:"));
        let _context_guard = if touches_session {
            Some(self.context_gate.write().await)
        } else {
            None
        };
        // Write lock first, as the loop's command acknowledgement does, so concurrent admissions
        // wait for busy_timeout instead of failing their deferred read-to-write upgrade.
        let mut tx = destination.begin_with("BEGIN IMMEDIATE").await?;
        if let Some(created) = created {
            let exists: i64 = sqlx::query_scalar("SELECT count(*) FROM docs WHERE key=?")
                .bind(format!("session:{sid}"))
                .fetch_one(&mut *tx)
                .await?;
            if exists != 0 {
                return Err(anyhow!("Session identifier already exists"));
            }
            // Write only the newly prepared session/mode before message guards.
            // Rollback also removes these records and both notification stages.
            for prefix in ["session", "session_mode"] {
                let name = format!("{prefix}:{sid}");
                let position = docs
                    .iter()
                    .position(|(key, _)| key == &name)
                    .ok_or_else(|| anyhow!("First-message session records missing"))?;
                let (name, value) = docs.remove(position);
                self.write_document(&mut tx, &name, &value).await?;
            }
            self.stage_notification(
                &mut tx,
                &format!("created:{sid}"),
                "session.created",
                sid,
                None,
                None,
            )
            .await?;
            sqlx::query(
                "INSERT INTO events(session_id,kind,payload) VALUES(?,'session_created',?)",
            )
            .bind(sid)
            .bind(self.encode_user_record(created)?)
            .execute(&mut *tx)
            .await?;
        }
        if matches!(kind, "message" | "manager_submission") && payload["role"] == "user" {
            sqlx::query("UPDATE docs SET key=key WHERE key=?")
                .bind(format!("session:{sid}"))
                .execute(&mut *tx)
                .await?;
            self.require_active_session(&mut tx, sid).await?;
            let existing:i64=sqlx::query_scalar("SELECT COUNT(*) FROM run_index WHERE session_id=? AND id!=? AND status NOT IN ('completed','cancelled','failed','parked')")
                .bind(sid).bind(payload["run_id"].as_str().unwrap_or("")).fetch_one(&mut *tx).await?;
            if existing > 0 {
                return Err(anyhow!("Session already has an active run"));
            }
            let pending: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key=?")
                .bind(format!("manager_pending:{sid}"))
                .fetch_one(&mut *tx)
                .await?;
            if pending != 0 {
                return Err(anyhow!("Resolve the pending message review first"));
            }
        }
        for (_, run) in docs.iter().filter(|(key, _)| key.starts_with("run:")) {
            if !matches!(
                run["status"].as_str(),
                Some("completed" | "cancelled" | "failed")
            ) {
                self.require_active_session(
                    &mut tx,
                    run["session_id"]
                        .as_str()
                        .ok_or_else(|| anyhow!("Run has no session"))?,
                )
                .await?;
            }
        }
        if let Some((_, run)) = docs.iter_mut().find(|(key, _)| key.starts_with("run:")) {
            let rid = run["id"]
                .as_str()
                .ok_or_else(|| anyhow!("Run has no id"))?
                .to_owned();
            let expected = run["run_revision"].as_u64().unwrap_or(0);
            if let Some(raw) =
                sqlx::query_scalar::<_, Vec<u8>>("SELECT value FROM docs WHERE key=?")
                    .bind(format!("run:{rid}"))
                    .fetch_optional(&mut *tx)
                    .await?
            {
                let previous = self.decode_document(&mut tx, &raw).await?;
                if previous["history_removed"] == true {
                    return Err(anyhow!("Run removed by Undo"));
                }
                if previous["generation"] != run["generation"]
                    || previous["lease_epoch"] != run["lease_epoch"]
                    || previous["run_revision"].as_u64().unwrap_or(0) != expected
                    || (!override_fence
                        && matches!(
                            previous["status"].as_str(),
                            Some("completed" | "cancelled" | "failed")
                        )
                        && previous != *run)
                {
                    return Err(anyhow!("Run fence rejected stale command"));
                }
            } else if expected != 0 {
                return Err(anyhow!("Run revision missing"));
            }
            run["run_revision"] = json!(expected + 1);
        }
        // A reviewed message settles its form when it is accepted (`review_outcome`).
        if let Some(row) = form.as_ref().filter(|_| kind != "manager_submission") {
            let goes_on = requests::form_answered_in(&mut tx, self, row).await?;
            let run = docs.iter().find(|(key, _)| key.starts_with("run:"));
            if let Some(rid) = run
                .and_then(|(_, run)| run["id"].as_str())
                .filter(|_| goes_on)
            {
                requests::resumed_in(&mut tx, row, rid).await?;
            }
        }
        let command_id = docs
            .iter()
            .find(|(key, _)| key.starts_with("receipt:"))
            .map(|(key, _)| key.clone());
        let automated = started_by_automation(&docs);
        for (key, value) in docs {
            self.write_document(&mut tx, &key, &value).await?;
            if key.starts_with("run:") {
                self.index_run(&mut tx, &value).await?;
                self.stage_run_notification(&mut tx, &value).await?;
                self.stage_session_notice(&mut tx, &value).await?;
            }
        }
        if matches!(kind, "message" | "manager_submission" | "human_message")
            && payload["role"] == "user"
        {
            let run_id = payload["run_id"]
                .as_str()
                .ok_or_else(|| anyhow!("User message has no run ID"))?;
            let text = payload["content"]
                .as_str()
                .ok_or_else(|| anyhow!("User message has no content"))?;
            if payload["module_silent"] != true {
                self.insert_chat(&mut tx, sid, run_id, "user", &json!(text))
                    .await?;
            }
            // Every user request (a silent automation's trigger too) gets a task gate label; one
            // under review gets it when it is accepted.
            if kind != "manager_submission" {
                let request = format!("user:{run_id}");
                self.record_message_request(&mut tx, sid, &request, text, automated)
                    .await?;
            }
            self.write_document(&mut tx,&format!("message_meta:{run_id}"),
                &json!({"author_id":payload["author_id"].as_str().unwrap_or(self.current_user_id()),"context_eligible":kind=="message","queued":false})).await?;
            if kind == "message" {
                self.begin_session_naming(&mut tx, sid, run_id, payload)
                    .await?;
            }
            // Chat shows the author's message; model context also includes
            // the validated attachment text, committed in this same transaction.
            let context_content = payload["context_content"].as_str().unwrap_or(text);
            if kind == "message" {
                self.insert_interaction(
                    &mut tx,
                    sid,
                    run_id,
                    "user",
                    &json!({"role":"user","content":context_content}),
                )
                .await?;
            }
        }
        if kind == "session_created" {
            self.stage_notification(
                &mut tx,
                &format!("created:{sid}"),
                "session.created",
                sid,
                None,
                None,
            )
            .await?;
        }
        if kind != "message" {
            // A progress update names its run so the log keeps only the newest per run.
            sqlx::query("INSERT INTO events(session_id,kind,payload,run_id) VALUES(?,?,?,?)")
                .bind(sid)
                .bind(kind)
                .bind(self.encode_for_pool(destination, payload)?)
                .bind(
                    (kind == "run_status")
                        .then(|| {
                            payload["run_id"]
                                .as_str()
                                .or_else(|| payload["id"].as_str())
                        })
                        .flatten(),
                )
                .execute(&mut *tx)
                .await?;
        }
        if !sid.is_empty() && (kind == "message" || kind == "run_status") {
            let run_id = payload["run_id"]
                .as_str()
                .or_else(|| payload["id"].as_str())
                .ok_or_else(|| anyhow!("Run command has no id"))?;
            let command_id = command_id.unwrap_or_else(|| format!("{kind}:{run_id}"));
            self.tell_loop(&mut tx, &command_id, run_id, kind, &payload["status"])
                .await?;
        }
        tx.commit().await?;
        if touches_session {
            let mut context_cache = self.context_cache.lock().unwrap();
            for key in &touched {
                if let Some(sid) = key.strip_prefix("session:") {
                    context_cache.invalidate(&self.context_cache_key(sid));
                }
            }
        }
        Ok(())
    }
    fn access_repository(&self) -> webagent_access::storage::Repository<'_, crate::Store> {
        webagent_access::storage::Repository::new(
            &self.root,
            &self.app_pool,
            &self.accounts_pool,
            &self.agent_pool,
            &self.agent_id,
            &self.user_id,
            self,
        )
    }
    fn models_repository(&self) -> webagent_models::storage::Repository<'_, crate::Store> {
        webagent_models::storage::Repository::new(
            &self.root,
            &self.app_pool,
            &self.accounts_pool,
            &self.agent_pool,
            &self.agent_id,
            &self.user_id,
            self,
        )
    }
}

// Storage primitives decode through this handle's agent key and plaintext policy.
impl webagent_storage::ScopedCodec for Store {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::seal(self, value)
    }
    fn unseal(&self, data: &[u8]) -> Result<Value> {
        StoreCore::unseal(self, data)
    }
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::encode_user_record(self, value)
    }
}

// The codec itself lives on StoreCore in host-core; Store forwards for modules bound to it.
impl webagent_access::storage::RecordCodec for Store {
    fn seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.core.seal(value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        self.core.unseal(value)
    }
    fn seal_account(&self, value: &Value) -> Result<Vec<u8>> {
        self.core.seal_account(value)
    }
    fn unseal_account(&self, value: &[u8]) -> Result<Value> {
        self.core.unseal_account(value)
    }
    fn encode_application(&self, value: &Value) -> Result<Vec<u8>> {
        webagent_access::storage::RecordCodec::encode_application(&self.core, value)
    }
    fn seal_agent(&self, value: &Value) -> Result<Vec<u8>> {
        self.core.seal_agent(value)
    }
    fn unseal_agent(&self, value: &[u8]) -> Result<Value> {
        self.core.unseal_agent(value)
    }
    fn seal_agent_for(&self, agent: &str, value: &Value) -> Result<Vec<u8>> {
        self.core.seal_agent_for(agent, value)
    }
    fn unseal_agent_for(&self, agent: &str, value: &[u8]) -> Result<Value> {
        self.core.unseal_agent_for(agent, value)
    }
    fn session_record_in<'a>(
        &'a self,
        connection: &'a mut sqlx::SqliteConnection,
        sid: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        StoreCore::session_record_in(self, connection, sid)
    }
}

impl webagent_models::storage::RuntimeStorage for Store {
    fn models_pool(&self) -> &SqlitePool {
        &self.models_pool
    }
    fn models_seal(&self, value: &Value) -> Result<Vec<u8>> {
        self.models_cipher.seal(value)
    }
    fn models_unseal(&self, data: &[u8]) -> Result<Value> {
        self.models_cipher.unseal(data)
    }
    fn user_models<'a>(
        &'a self,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<webagent_models::storage::UserModels>> + Send + 'a
    {
        async move {
            let (pool, cipher) = StoreCore::user_models_db(self, user).await?;
            let opener = cipher.clone();
            Ok(webagent_models::storage::UserModels::new(
                user,
                pool,
                move |value| cipher.seal(value),
                move |data| opener.unseal(data),
            ))
        }
    }
    fn agent_pool<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<SqlitePool>> + Send + 'a {
        async move {
            if !access::valid_agent_id(agent) {
                return Err(anyhow!("Invalid agent identity"));
            }
            // Catalog transactions already hold an app connection; initialized handles avoid pool reentry.
            // This handle's key belongs to its own pool, not to one opened after a return.
            if self.agent_id == agent && self.agent_pool.is_closed() {
                return Err(anyhow!("The agent was closed meanwhile; open it again"));
            }
            if let Some(pool) = self.ready_agent_pool(agent).await? {
                return Ok(pool);
            }
            Ok(self.for_agent(agent).await?.agent_pool.clone())
        }
    }
    fn agent_stopped<'a>(
        &'a self,
        agent: &'a str,
    ) -> impl std::future::Future<Output = Result<bool>> + Send + 'a {
        async move { Ok(self.agent_stop(agent).await?.is_some()) }
    }
    fn user_pool<'a>(
        &'a self,
        user: &'a str,
    ) -> impl std::future::Future<Output = Result<SqlitePool>> + Send + 'a {
        async move { Ok(self.for_user(user).await?.pool.clone()) }
    }
    /// Read through that agent's own view, so its records decode with its key.
    fn agent_document<'a>(
        &'a self,
        agent: &'a str,
        key: &'a str,
    ) -> impl std::future::Future<Output = Result<Option<Value>>> + Send + 'a {
        async move {
            let view = self.for_agent(agent).await?;
            let raw: Option<Vec<u8>> = sqlx::query_scalar("SELECT value FROM docs WHERE key=?")
                .bind(key)
                .fetch_optional(&view.agent_pool)
                .await?;
            raw.map(|raw| StoreCore::unseal(&view, &raw)).transpose()
        }
    }
}

impl webagent_manager::storage::RecordEffects for Store {
    fn unseal_agent(&self, agent: &str, bytes: &[u8]) -> Result<Value> {
        StoreCore::unseal_agent_for(self, agent, bytes)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        StoreCore::unseal(self, value)
    }
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::encode_user_record(self, value)
    }
    /// The sender of the message reads it, so it names no cost of a catalog model.
    fn public_usage(&self, value: &Value) -> Value {
        let mut usage = webagent_usage::public(value);
        webagent_usage::hide_catalog_cost(&mut usage);
        usage
    }
    fn record_usage(&self, record: &mut Value, response: &Value) {
        webagent_usage::record(record, response)
    }
    async fn agent_pool<'a>(&'a self, id: &'a str) -> Result<SqlitePool> {
        Ok(self.for_agent(id).await?.agent_pool.clone())
    }
    async fn list_documents<'a>(&'a self, prefix: &'a str) -> Result<Vec<Value>> {
        self.list(prefix).await
    }
    async fn read_document<'a>(&'a self, key: &'a str) -> Result<Option<Value>> {
        self.get(key).await
    }
    async fn requester_claim_ready<'a>(&'a self, run: &'a Value) -> Result<bool> {
        StorageStore::requester_claim_ready(self, run).await
    }
    async fn run_chat_exists<'a>(&'a self, run: &'a Value) -> Result<bool> {
        <Store as crate::participation::ParticipationStoreExt>::run_chat_exists(self, run).await
    }
    async fn reconcile_requester_slots(&self) -> Result<()> {
        StorageStore::reconcile_requester_slots(self).await
    }
    async fn require_active_session_in<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        sid: &'a str,
    ) -> Result<()>
    where
        'c: 'a,
    {
        self.require_active_session(tx, sid).await
    }
    async fn write_document_in<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        key: &'a str,
        value: &'a Value,
    ) -> Result<()>
    where
        'c: 'a,
    {
        self.write_document(tx, key, value).await
    }
    async fn earlier_messages<'a>(
        &'a self,
        sid: &'a str,
        id: &'a str,
        writer: &'a str,
    ) -> Result<Vec<webagent_manager::incoming_message::Earlier>> {
        crate::review_context::earlier(self, sid, id, writer).await
    }
    async fn review_pictures<'a>(&'a self, record: &'a Value) -> Result<Vec<String>> {
        crate::review_context::pictures(self, record).await
    }
    async fn review_used<'a>(&'a self, agent: &'a str, used: &'a webagent_manager::ReviewCall<'a>) {
        crate::review_outcome::used(self, agent, used).await
    }
    async fn review_uncounted<'a>(&'a self, record: &'a Value) -> Result<()> {
        crate::review_outcome::uncount(self, record).await
    }
    async fn review_recorded<'a>(&'a self, record: &'a Value) {
        crate::review_outcome::record(self, record).await
    }
    async fn review_refused_in<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        sid: &'a str,
        id: &'a str,
        record: &'a Value,
    ) -> Result<()>
    where
        'c: 'a,
    {
        crate::review_outcome::refused_in(self, tx, sid, id, record).await
    }
    async fn review_accepted_in<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        sid: &'a str,
        id: &'a str,
        record: &'a Value,
    ) -> Result<Value>
    where
        'c: 'a,
    {
        let mut run = record["run"].clone();
        let text = &record["message"]["content"];
        let automated = webagent_actions::intent::started_by_another(&run);
        let row =
            crate::review_outcome::accepted_in(self, tx, sid, id, text, automated, record).await?;
        if let Some(row) = &row {
            requests::resumed_in(tx, row, id).await?;
        } else if record["restores"]["form"].is_string() {
            // The outside agent took its request back meanwhile: the run is not for it.
            if let Some(run) = run.as_object_mut() {
                run.remove("outside");
            }
        }
        Ok(run)
    }
    async fn admit_message_in<'a, 'c>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'c, sqlx::Sqlite>,
        id: &'a str,
        sid: &'a str,
        run: &'a Value,
        message: &'a Value,
        command_id: &'a str,
    ) -> Result<()>
    where
        'c: 'a,
    {
        self.require_active_session(tx, sid).await?;
        self.require_chat(tx, run).await?;
        let count:i64=sqlx::query_scalar("SELECT COUNT(*) FROM run_index WHERE session_id=? AND status NOT IN ('completed','cancelled','failed','parked')")
                .bind(sid).fetch_one(&mut **tx).await?;
        if count != 0 {
            return Err(anyhow!("Session already has unresolved work"));
        }
        self.write_document(tx, &format!("run:{id}"), run).await?;
        self.index_run(tx, run).await?;
        self.write_document(
            tx,
            &format!("message_meta:{id}"),
            &json!({"author_id":message["author_id"],"context_eligible":true,"queued":false}),
        )
        .await?;
        // Naming begins only after the manager admits the message.
        self.begin_session_naming(tx, sid, id, message).await?;
        let text = message["context_content"]
            .as_str()
            .or_else(|| message["content"].as_str())
            .ok_or_else(|| anyhow!("Review message missing"))?;
        self.insert_interaction(tx, sid, id, "user", &json!({"role":"user","content":text}))
            .await?;
        sqlx::query("INSERT INTO loop_commands(command_id,run_id,schema_version,kind,payload,created_at) VALUES(?,?,1,'message',?,strftime('%s','now'))")
                .bind(command_id).bind(id).bind(self.encode_user_record(&json!({"schema_version":1,"run_id":id,"kind":"message","status":"queued"}))?)
                .execute(&mut **tx).await?;
        Ok(())
    }
}

impl webagent_webapp::preferences::RecordCodec for Store {
    fn encode_user_record(&self, value: &Value) -> Result<Vec<u8>> {
        StoreCore::encode_user_record(self, value)
    }
    fn unseal(&self, value: &[u8]) -> Result<Value> {
        StoreCore::unseal(self, value)
    }
}

/// Whether the run among `docs`, which a message is stored with, is an automation's, another
/// agent's or an outside agent's: that message is not the person's own words.
pub(crate) fn started_by_automation(docs: &[(String, Value)]) -> bool {
    docs.iter().any(|(key, value)| {
        let run = if key.starts_with("manager_review:") {
            &value["run"]
        } else {
            value
        };
        (key.starts_with("run:") || key.starts_with("manager_review:"))
            && webagent_actions::intent::started_by_another(run)
    })
}

/// Whether `run` has just ended `failed` and not yet been filed: marks it (`failure_filed`, saved
/// with the run) and returns whose failure it is, `None` inside when no owner can be matched
/// (docs/issue-reporting.md, "System failures"; whether it counts is decided at filing). A run
/// that left `failed` loses the mark, so a later failure files again. Cancelled, stopped and
/// paused runs are never filed.
fn failure_to_file(run: &mut Value) -> Option<Option<webagent_issue_reporting::system::Owner>> {
    if run["status"] != "failed" {
        if let Some(fields) = run.as_object_mut() {
            fields.remove("failure_filed");
        }
        return None;
    }
    if run["failure_filed"] == true {
        return None;
    }
    run["failure_filed"] = json!(true);
    Some(webagent_issue_reporting::system::run_owner(run))
}

/// After the save: queue the failed run's filing, or take the mark back when the save failed.
fn failure_filed(
    run: &mut Value,
    filing: Option<Option<webagent_issue_reporting::system::Owner>>,
    saved: bool,
) {
    match filing {
        Some(_) if !saved => {
            if let Some(fields) = run.as_object_mut() {
                fields.remove("failure_filed");
            }
        }
        Some(Some(owner)) => webagent_issue_reporting::system::report_failed_run(
            run["phase"].as_str().unwrap_or(""),
            run["error"].as_str().unwrap_or(""),
            run["id"].as_str().unwrap_or(""),
            owner,
        ),
        _ => {}
    }
}

impl Store {
    /// Put the new `run` in the loop's queue inside the caller's write transaction, which
    /// stores something of its own with it. For a run no message starts; the caller has
    /// reserved its place (`reserve_requester_run`) and wakes the loop after the commit.
    pub async fn queue_run_in(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        run: &mut Value,
    ) -> Result<()> {
        let text = |value: &Value, what: &str| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| anyhow!("Run has no {what}"))
        };
        let id = text(&run["id"], "id")?;
        let sid = text(&run["session_id"], "session")?;
        let key = format!("run:{id}");
        let known: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM docs WHERE key=?")
            .bind(&key)
            .fetch_one(&mut **tx)
            .await?;
        if known != 0 {
            return Err(anyhow!("Run already exists"));
        }
        run["run_revision"] = json!(1);
        // Checks that the chat is active and the account still takes part in it.
        self.write_document(tx, &key, run).await?;
        self.index_run(tx, run).await?;
        let shown = webagent_run_presentation::public_run(run);
        sqlx::query(
            "INSERT INTO events(session_id,kind,payload,run_id) VALUES(?,'run_status',?,?)",
        )
        .bind(&sid)
        .bind(self.encode_user_record(&shown)?)
        .bind(&id)
        .execute(&mut **tx)
        .await?;
        let command_id = format!("run_status:{id}");
        self.tell_loop(tx, &command_id, &id, "run_status", &run["status"])
            .await
    }

    /// The loop's command and event for run `run_id`.
    async fn tell_loop(
        &self,
        tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
        command_id: &str,
        run_id: &str,
        kind: &str,
        status: &Value,
    ) -> Result<()> {
        let command = json!({"schema_version":1,"run_id":run_id,"kind":kind,"status":status});
        let event = json!({"schema_version":1,"run_id":run_id,"kind":kind});
        sqlx::query("INSERT INTO loop_commands(command_id,run_id,schema_version,kind,payload,created_at) VALUES(?,?,1,?,?,strftime('%s','now'))")
            .bind(command_id)
            .bind(run_id)
            .bind(kind)
            .bind(self.encode_user_record(&command)?)
            .execute(&mut **tx)
            .await?;
        sqlx::query("INSERT INTO loop_events(run_id,schema_version,kind,payload,created_at) VALUES(?,1,?,?,strftime('%s','now'))")
            .bind(run_id)
            .bind(kind)
            .bind(self.encode_user_record(&event)?)
            .execute(&mut **tx)
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod failure_filing_tests {
    use super::*;

    #[test]
    /// A failed run is filed once; leaving `failed` clears the mark; others never file.
    fn a_failed_run_files_once_per_failure() {
        use webagent_issue_reporting::system::Owner;
        let mut run = json!({"status":"failed","task_admin":true});
        assert_eq!(failure_to_file(&mut run), Some(Some(Owner::Administrator)));
        assert_eq!(failure_to_file(&mut run), None);
        run["status"] = json!("running");
        assert_eq!(failure_to_file(&mut run), None);
        assert!(run.get("failure_filed").is_none());
        run["status"] = json!("failed");
        assert_eq!(failure_to_file(&mut run), Some(Some(Owner::Administrator)));
        let mut theirs = json!({"status":"failed","requester_user_id":"u","agent_id":"a"});
        let owner = Owner::Account {
            account: "u".into(),
            agent: Some("a".into()),
        };
        assert_eq!(failure_to_file(&mut theirs), Some(Some(owner)));
        let mut unmatched = json!({"status":"failed"});
        assert_eq!(failure_to_file(&mut unmatched), Some(None));
        let mut stopped = json!({"status":"stopped","task_admin":true});
        assert_eq!(failure_to_file(&mut stopped), None);
        failure_filed(&mut run, Some(Some(Owner::Administrator)), false);
        assert!(run.get("failure_filed").is_none());
    }
}
