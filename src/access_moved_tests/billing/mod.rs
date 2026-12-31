//! The connection to the private billing service (docs/billing.md), against a pretend one: the
//! contract's examples in `examples_tests`, the administrator's routes in `admin_tests`, faults and lasting conditions in `connection_tests`.
mod admin_tests;
mod connection_tests;
mod examples_tests;
pub(crate) mod pretend;

use crate::access_test_prelude::*;
use crate::model_selection::Transport;
use crate::platform_catalog::{Entry, Mutation, PlatformModelsStoreExt};
use crate::plus_tier_moved_tests::{account, add_tier, member};
use crate::runtime_tests::fixture;
use crate::*;
use pretend::{soon, Conn, Pretend};
use sqlx::SqlitePool;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use webagent_access::billing::Config;
use webagent_access::repository::PaidSource;
use webagent_app_access::billing::{keep, Hub, Pace, Unanswered};

/// The moment most examples of the contract play at.
const NOW: i64 = 1_798_275_600;
const BILLING_ID: &str = "b_7f3a9c2e51d0";
const VERSION: &str = "25b47e392";

/// An installation whose connection runs, with an owner and a person with a gifted plan.
pub(crate) struct World {
    root: tempfile::TempDir,
    app: App,
    pub(crate) hub: Arc<Hub>,
    /// What the settings file says; `None`: it cannot be read.
    settings: Arc<Mutex<Option<Config>>>,
    running: Option<tokio::task::JoinHandle<()>>,
    owner: String,
    gift: String,
}

/// A pace at which nothing keeps a test waiting.
fn fast() -> Pace {
    Pace {
        follow: Duration::from_millis(10),
        look: Duration::from_millis(10),
        repeat: Duration::from_millis(40),
        retry: (Duration::from_millis(10), Duration::from_millis(40)),
        refused_list: Duration::from_millis(60),
        other_version: Duration::from_millis(10),
        start: Duration::from_millis(300),
    }
}

impl World {
    /// The connection does not run yet; its settings name the socket in the test's folder.
    async fn still() -> Self {
        let (root, app) = fixture().await;
        add_tier(&app, "plus").await;
        let owner = member(&app, "owner", "free").await;
        Self::over(root, app, owner).await
    }

    /// [`Self::still`] for an installation that is there already, with the socket in `root`.
    pub(crate) async fn over(root: tempfile::TempDir, app: App, owner: String) -> Self {
        let gift = member(&app, "gift", "free").await;
        let hub = Hub::of(&app);
        hub.set_pace(fast());
        hub.set_clock(Some(NOW));
        let uid = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata(root.path()).unwrap());
        let settings = Config {
            socket_path: Some(root.path().join("billing.sock").to_str().unwrap().into()),
            service_uid: Some(uid),
            request_timeout_seconds: 20,
            alert_after_minutes: 10,
            pause_after_minutes: 60,
        };
        Self {
            root,
            app,
            hub,
            settings: Arc::new(Mutex::new(Some(settings))),
            running: None,
            owner,
            gift,
        }
    }

    pub(crate) fn start(&mut self) {
        let settings = self.settings.clone();
        let read = move || {
            let settings = settings.lock().unwrap().clone();
            settings.ok_or_else(|| anyhow::anyhow!("no settings"))
        };
        // As after a restart of the API: the old process ended with its own token.
        self.app.stop = tokio_util::sync::CancellationToken::new();
        self.running = Some(tokio::spawn(keep(self.app.clone(), VERSION.into(), read)));
    }

    async fn stop(&mut self) {
        self.app.stop.cancel();
        if let Some(running) = self.running.take() {
            soon("the end of the service", running).await.unwrap();
        }
    }

    fn change(&self, change: impl FnOnce(&mut Config)) {
        change(self.settings.lock().unwrap().as_mut().unwrap());
    }

    pub(crate) fn socket(&self) -> PathBuf {
        self.root.path().join("billing.sock")
    }

    fn pool(&self) -> &SqlitePool {
        &self.app.store.app_pool
    }

    /// The database that holds the tables `sql` names: the accounts' or the application's.
    fn pool_of(&self, sql: &str) -> &SqlitePool {
        let accounts = ["user_accounts", "account_tiers", "tier_change"];
        if accounts.iter().any(|table| sql.contains(table)) {
            &self.app.store.accounts_pool
        } else {
            self.pool()
        }
    }

    async fn sql(&self, sql: &str) {
        sqlx::raw_sql(sql).execute(self.pool_of(sql)).await.unwrap();
    }

    async fn number(&self, sql: &str) -> i64 {
        sqlx::query_scalar::<_, Option<i64>>(sql)
            .fetch_one(self.pool_of(sql))
            .await
            .unwrap()
            .unwrap_or(-1)
    }

    /// Waits until `sql` gives `wanted`.
    async fn until(&self, sql: &str, wanted: i64) {
        soon(sql, async {
            while self.number(sql).await != wanted {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
    }

    /// Catalog entries of an id, provider model and transport each.
    fn entries(models: &[(String, String, Transport)]) -> BTreeMap<String, Entry> {
        let entry = |(id, model, transport): &(String, String, Transport)| {
            // The only thing a local model can do.
            let local = *transport == Transport::Local;
            let entry = Entry {
                id: id.clone(),
                display_name: id.clone(),
                upstream_model: model.clone(),
                transport: *transport,
                capabilities: [if local { "decision" } else { "text" }.to_owned()].into(),
                bridge_client: transport.provider_id().is_bridge().then(|| "client".into()),
                bridge_route: None,
                compaction: Default::default(),
                effort: None,
                backups: Vec::new(),
                auto_resume_on_usage_reset: false,
                administrators_only: false,
            };
            (id.clone(), entry)
        };
        models.iter().map(entry).collect()
    }

    /// Publishes a Model catalog of these entries.
    async fn publish(&self, models: &[(String, String, Transport)]) {
        let entries = Self::entries(models);
        let store = &self.app.store;
        let known = store.models_repository().platform_roster().await.unwrap();
        let known = known.map_or(0, |roster| roster.revision);
        store
            .mutate_platform_roster(known, Mutation::Draft { entries }, "admin")
            .await
            .unwrap();
        store
            .mutate_platform_roster(known + 1, Mutation::Publish { rollback: None }, "admin")
            .await
            .unwrap();
    }

    async fn alerts(&self, kind: &str) -> i64 {
        let sql = format!("SELECT COUNT(*) FROM admin_alerts WHERE kind='{kind}'");
        self.number(&sql).await
    }

    /// A paid plan as billing gives it, from `since`.
    async fn pay(&self, user: &str, until: i64, since: i64) {
        let grant = PaidSource {
            tier: "plus".into(),
            until: until.unsigned_abs(),
            reference: format!("{BILLING_ID}:grant:17"),
        };
        self.app
            .store
            .apply_paid_grant(user, &grant, since.unsigned_abs())
            .await
            .unwrap();
    }

    /// The administrator's choice for `user`.
    async fn choose(&self, user: &str, tier: &str) {
        let known = account(&self.app, user).await["access_revision"]
            .as_u64()
            .unwrap();
        self.app
            .store
            .update_account_tier(user, known, AccountStatus::Active, tier, None)
            .await
            .unwrap();
    }

    /// Records calls numbered `first` to `last` that finished at `at`.
    async fn calls(&self, first: i64, last: i64, owner: &str, at: i64) {
        sqlx::query(
            "WITH RECURSIVE n(seq) AS (SELECT ? UNION ALL SELECT seq+1 FROM n WHERE seq<?)
            INSERT INTO catalog_calls(seq,call_id,owner_id,agent_id,requester_id,entry_id,model,
                kind,input,cached_input,cache_write,output,outcome,estimated,cost_micros,billable,
                started_at,finished_at)
            SELECT seq,'c_'||seq,?,'agent-example',?,'example_text','example-text-1','reply',
                1000,0,0,10,'completed',0,NULL,1,?,? FROM n",
        )
        .bind(first)
        .bind(last)
        .bind(owner)
        .bind(owner)
        .bind(at)
        .bind(at)
        .execute(self.pool())
        .await
        .unwrap();
    }

    /// Greets as a billing program that charges.
    async fn greet(&self, billing: &Pretend, state: &str) -> (Conn, Value) {
        let mut conn = billing.accept().await;
        let hello = conn.expect("hello").await;
        conn.reply(&hello, greeting(BILLING_ID, state)).await;
        (conn, hello)
    }

    /// [`Self::greet`], and takes the account list.
    pub(crate) async fn connect(&self, billing: &Pretend, state: &str) -> Conn {
        let (mut conn, _) = self.greet(billing, state).await;
        let list = conn.expect("owner_tiers").await;
        conn.reply(&list, json!({"ok":true,"result":"applied"}))
            .await;
        conn
    }
}

impl Drop for World {
    fn drop(&mut self) {
        self.app.stop.cancel();
    }
}

fn greeting(billing_id: &str, state: &str) -> Value {
    let since = (state != "waiting").then_some(NOW - 86_400);
    json!({"ok":true,"protocol":2,"billing_version":"example-build","billing_id":billing_id,
        "state":state,"check_reason":null,"charging_since":since,"test_mode":true,
        "prices_revision":4})
}
