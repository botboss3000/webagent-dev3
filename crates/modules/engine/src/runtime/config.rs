//! Non-secret runtime authority: the live file `config/engine/loop-runtime.json`
//! (listed in `live-files.json`), read through the live loader on every use.
use crate::workflow;
use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::Write,
    path::{Path, PathBuf},
};
/// Static composition of the actual native schema catalog; no cached or copied authority.
pub trait SchemaCatalog: Clone + Send + Sync + 'static {
    fn schemas() -> Result<Vec<serde_json::Value>>;
}
/// Defaults can construct workflow ceilings without choosing a native catalog.
/// Live validation and IO require a real composition and fail closed otherwise.
#[derive(Clone)]
pub struct UnboundSchemas;
impl SchemaCatalog for UnboundSchemas {
    fn schemas() -> Result<Vec<serde_json::Value>> {
        bail!("Runtime schema catalog unavailable")
    }
}
/// Live runtime file, relative to the checkout.
pub const LIVE: &str = "config/engine/loop-runtime.json";
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scheduler {
    #[serde(default)]
    pub max_active_runs: usize,
    pub max_unresolved_runs: usize,
    pub poll_interval_ms: u64,
    pub recovery_interval_ms: u64,
    /// Background fallback only; task hints and earlier lease deadlines still wake immediately.
    #[serde(default = "default_background_rescan_interval_ms")]
    pub background_rescan_interval_ms: u64,
    /// On SIGTERM, how long running steps may finish before cut-off (planned restarts).
    #[serde(default = "default_drain_timeout_seconds")]
    pub drain_timeout_seconds: u64,
    /// How long a running tool call may keep a newly arrived user message waiting before
    /// it is detached into a background task and the model answers the message.
    #[serde(default)]
    pub message_detach_grace_ms: u64,
    /// Background tasks (detached tool calls, follow-ups) running at once across the server.
    #[serde(default = "default_max_background_workers")]
    pub max_background_workers: usize,
    /// Model-backed media requests (uploads, voice) handled at once; more are refused.
    #[serde(default = "default_max_media_requests")]
    pub max_media_requests: usize,
    /// Attachment downloads served at once; more wait up to ten seconds for a slot.
    #[serde(default = "default_max_attachment_reads")]
    pub max_attachment_reads: usize,
    /// Run steps of different accounts that one loop process runs side by side (1 to 16;
    /// account-locks R1). 1 keeps every step exclusive, as before. Read when the loop starts.
    #[serde(default = "default_step_parallelism")]
    pub step_parallelism: usize,
    /// Agent-loop processes in the loop container (1 to 16), each serving its share of the
    /// accounts. Read when the loop container starts: a change takes effect at its restart.
    /// Left out of the file at 1, so a release without this setting can still read it.
    #[serde(default = "default_loops", skip_serializing_if = "is_one_loop")]
    pub loops: u32,
    /// LOOP-WRITER: records the loop's shared-database writer queues before a run step waits
    /// for room (16 to 65,536).
    #[serde(default = "default_writer_queue")]
    pub writer_queue: usize,
    /// Shortest time between two of the writer's transactions, in milliseconds (1 to 1,000).
    #[serde(default = "default_writer_interval_ms")]
    pub writer_interval_ms: u64,
    /// Most records in one of the writer's transactions (1 to 5,000).
    #[serde(default = "default_writer_batch")]
    pub writer_batch: usize,
    /// Seconds between the periodic full passes of the requester-slot reconcile (5 to 3,600;
    /// admission-lock R5), read live before each wait.
    #[serde(default = "default_slot_reconcile_seconds")]
    pub slot_reconcile_seconds: u64,
    /// How long a queued run may stay refused without a break for a reason that can pass
    /// (a pending account, a policy or page setting) before it ends stopped (#440).
    #[serde(default = "default_refused_run_expiry_seconds")]
    pub refused_run_expiry_seconds: u64,
    /// P1 fallback: an account the scheduler's plain read finds idle still gets a full visit
    /// once its last full visit in this process is this many seconds old (0 = never; at most
    /// 3,600), read live on every pass.
    #[serde(default = "default_idle_full_visit_seconds")]
    pub idle_full_visit_seconds: u64,
    /// dispatch_work release 1: compare the plain read with the `dispatch_work` table on each
    /// pass (one read per opened account, counted only). False skips the read entirely; read
    /// live on every pass.
    #[serde(default = "default_dispatch_work_compare")]
    pub dispatch_work_compare: bool,
    /// dispatch_work release 2: what decides whether the scheduler visits an account, read
    /// live on every pass: `plain_read` (default) or `table` (a row due in `dispatch_work`).
    #[serde(default)]
    pub dispatch_work_source: DispatchWorkSource,
}
/// The scheduler's visit decision source (`scheduler.dispatch_work_source`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchWorkSource {
    /// The plain read of run, command, message, notice and ledger state (as before).
    #[default]
    PlainRead,
    /// `EXISTS(dispatch_work WHERE due_at <= now)`; the plain read when that gives no verdict.
    Table,
}
fn default_dispatch_work_compare() -> bool {
    true
}
/// Default seconds before an account found idle gets a fallback full visit.
pub const DEFAULT_IDLE_FULL_VISIT_SECONDS: u64 = 60;
fn default_idle_full_visit_seconds() -> u64 {
    DEFAULT_IDLE_FULL_VISIT_SECONDS
}
/// Default seconds between periodic requester-slot reconcile passes.
pub const DEFAULT_SLOT_RECONCILE_SECONDS: u64 = 30;
fn default_slot_reconcile_seconds() -> u64 {
    DEFAULT_SLOT_RECONCILE_SECONDS
}
fn default_refused_run_expiry_seconds() -> u64 {
    86_400
}
fn default_writer_queue() -> usize {
    crate::usage_writer::DEFAULT_QUEUE
}
fn default_writer_interval_ms() -> u64 {
    crate::usage_writer::DEFAULT_INTERVAL_MS
}
fn default_writer_batch() -> usize {
    crate::usage_writer::DEFAULT_BATCH
}
impl Scheduler {
    /// The shared-database writer's settings.
    #[must_use]
    pub fn writer(&self) -> crate::usage_writer::Settings {
        crate::usage_writer::Settings {
            queue: self.writer_queue,
            interval_ms: self.writer_interval_ms,
            batch: self.writer_batch,
        }
    }
}
fn default_loops() -> u32 {
    1
}
fn is_one_loop(loops: &u32) -> bool {
    *loops == 1
}
fn default_max_background_workers() -> usize {
    4
}
fn default_max_media_requests() -> usize {
    4
}
fn default_step_parallelism() -> usize {
    1
}
fn default_max_attachment_reads() -> usize {
    16
}
fn default_drain_timeout_seconds() -> u64 {
    180
}
/// Existing runtime JSON keeps the deployed five-second default without a rewrite.
fn default_background_rescan_interval_ms() -> u64 {
    webagent_background_contracts::DEFAULT_RESCAN_INTERVAL_MS
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    pub max_context_bytes: usize,
    /// MODEL-BUDGET-PROFILES: optional operator estimates, not provider tokenizers
    /// or compaction settings. Keys are provider/model; unknown models use bytes.
    #[serde(default)]
    pub model_profiles: BTreeMap<String, ModelBudget>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelBudget {
    pub context_tokens: usize,
    pub output_reserve_tokens: usize,
    pub bytes_per_token: usize,
}
impl Context {
    /// Conservative logical-byte proxy; never expands the existing safety ceiling.
    /// Output reserve is budgeting only, not a claim about upstream output controls.
    pub fn ceiling(
        &self,
        selection: &webagent_models::provider::ProviderSelection,
    ) -> Result<usize> {
        self.ceiling_with(selection, 8_192)
    }

    /// Same ceiling with an explicit output reserve in tokens, so a prompt + the output the
    /// provider will be asked for fits the model's published context window.
    pub fn ceiling_with(
        &self,
        selection: &webagent_models::provider::ProviderSelection,
        output_reserve_tokens: usize,
    ) -> Result<usize> {
        let provider = serde_json::to_value(selection.provider)?
            .as_str()
            .unwrap_or("")
            .to_owned();
        let ceiling = self.max_context_bytes.min(
            selection
                .input_budget_bytes_with(output_reserve_tokens)?
                .unwrap_or(self.max_context_bytes),
        );
        match self
            .model_profiles
            .get(&format!("{provider}/{}", selection.model))
        {
            None => Ok(ceiling),
            Some(p) => {
                if p.context_tokens == 0
                    || p.output_reserve_tokens >= p.context_tokens
                    || !(1..=8).contains(&p.bytes_per_token)
                {
                    bail!("Invalid model budget profile");
                }
                Ok(ceiling.min(
                    (p.context_tokens - p.output_reserve_tokens)
                        .checked_mul(p.bytes_per_token)
                        .ok_or_else(|| anyhow::anyhow!("Model budget overflow"))?,
                ))
            }
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cache {
    /// Retired document cache budget: no longer used. Still accepted (and validated) in
    /// older files, never written, so the live file can drop it.
    #[serde(default, skip_serializing)]
    pub document_budget_bytes: usize,
    pub context_budget_bytes: usize,
}
// Explicit parallel modes are per tool; omitted tools reject multi-call batches.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tools {
    pub max_parallel_calls: usize,
    pub parallel_modes: BTreeMap<String, String>,
    /// Seconds a tool approval may wait before it counts as declined; 0 never expires.
    #[serde(default)]
    pub approval_expiry_seconds: u64,
    /// Session script limits (`script_save`).
    #[serde(default)]
    pub scripts: Scripts,
}
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scripts {
    /// Most steps in one script.
    pub max_steps: usize,
    /// Most scripts one conversation tree keeps.
    pub max_per_tree: usize,
    /// Most saved scripts one user keeps per agent.
    pub max_saved: usize,
}
impl Default for Scripts {
    fn default() -> Self {
        Self {
            max_steps: 20,
            max_per_tree: 100,
            max_saved: 50,
        }
    }
}
impl Default for Tools {
    fn default() -> Self {
        let parallel_modes = [
            "file_list",
            "file_read",
            "file_search",
            "source_review",
            "state_inspect",
            "prompt_slot_read",
        ]
        .into_iter()
        .map(|name| (name.to_owned(), "concurrent".to_owned()))
        .collect();
        Self {
            max_parallel_calls: 4,
            parallel_modes,
            approval_expiry_seconds: 0,
            scripts: Scripts::default(),
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workflow {
    /// Retired app-wide step and attempt limits: each agent's capability levels set them now
    /// (`access::runtime`). The live file may still hold them until it is next saved.
    #[serde(default, rename = "max_turns", skip_serializing)]
    pub retired_max_turns: Option<serde_json::Value>,
    #[serde(default, rename = "max_attempts", skip_serializing)]
    pub retired_max_attempts: Option<serde_json::Value>,
    pub max_publication_bytes: usize,
    pub modules: BTreeMap<String, Vec<String>>,
}
/// When the revision shadow compares only a sample of its checks (`runtime::shadow_sampling`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Sampling {
    /// Compare every check.
    Off,
    /// Sample while this loop's runs in flight are high against its ceiling.
    UnderLoad,
    /// Sample at any load (measurement and tests).
    Always,
}
impl Sampling {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Sampling::Off => "off",
            Sampling::UnderLoad => "under_load",
            Sampling::Always => "always",
        }
    }
}
/// Loop diagnostics that change no behaviour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Diagnostics {
    /// Warn when an account-database write transaction holds its lock at least this many
    /// milliseconds (`runtime::held_write`); 0 = off (no timing at all), at most 60,000.
    pub held_write_warn_ms: u64,
    /// Warn each time a loop dispatch step has waited this many more milliseconds
    /// (`runtime::dispatch_timing`); 0 = off, at most 60,000, 10,000 when left out.
    pub dispatch_wait_warn_ms: u64,
}
impl Default for Diagnostics {
    fn default() -> Self {
        Self {
            held_write_warn_ms: 0,
            dispatch_wait_warn_ms: super::dispatch_timing::DEFAULT_WARN_MS,
        }
    }
}
/// Revision shadow sampling settings. Only the shadow's own reads and comparison are skipped;
/// no access decision depends on them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RevisionShadow {
    pub sampling: Sampling,
    /// Sampling starts when this loop's runs in flight reach this percent of its share of the
    /// server's run limit, `max_active_runs / loops` rounded up (1 to 100).
    pub high_percent: u32,
    /// Sampling ends after runs in flight stay below this percent (0 to `high_percent`)...
    pub low_percent: u32,
    /// ...for this many seconds (0 to 3,600).
    pub hold_seconds: u64,
    /// While sampling, one check in this many is compared, per check kind (1 to 1,000; 1 = all).
    pub sample_every: u32,
}
impl Default for RevisionShadow {
    fn default() -> Self {
        Self {
            sampling: Sampling::UnderLoad,
            high_percent: 80,
            low_percent: 60,
            hold_seconds: 60,
            sample_every: 10,
        }
    }
}
impl RevisionShadow {
    /// The bounds `Config::validate` enforces.
    #[must_use]
    pub fn valid(&self) -> bool {
        (1..=100).contains(&self.high_percent)
            && self.low_percent <= self.high_percent
            && self.hold_seconds <= 3600
            && (1..=1000).contains(&self.sample_every)
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(bound = "")]
pub struct Config<C: SchemaCatalog = UnboundSchemas> {
    #[serde(skip)]
    catalog: std::marker::PhantomData<C>,
    pub schema_version: u32,
    pub scheduler: Scheduler,
    pub context: Context,
    pub cache: Cache,
    #[serde(default)]
    pub tools: Tools,
    pub workflow: Workflow,
    /// A missing section takes the defaults.
    #[serde(default)]
    pub revision_shadow: RevisionShadow,
    /// A missing section takes the defaults (every diagnostic off).
    #[serde(default)]
    pub diagnostics: Diagnostics,
    /// Scout's limits; a missing section takes the defaults (`docs/scout.md`, Live settings).
    #[serde(default)]
    pub scout: crate::tools::scout::Limits,
}
// Bootstrap only. Once present, the validated data file is the sole authority.
impl<C: SchemaCatalog> Default for Config<C> {
    fn default() -> Self {
        Self {
            catalog: std::marker::PhantomData,
            schema_version: 2,
            scheduler: Scheduler {
                max_active_runs: 0,
                max_unresolved_runs: 200,
                poll_interval_ms: 300,
                recovery_interval_ms: 10000,
                background_rescan_interval_ms: default_background_rescan_interval_ms(),
                drain_timeout_seconds: default_drain_timeout_seconds(),
                message_detach_grace_ms: 0,
                max_background_workers: default_max_background_workers(),
                max_media_requests: default_max_media_requests(),
                max_attachment_reads: default_max_attachment_reads(),
                step_parallelism: default_step_parallelism(),
                loops: default_loops(),
                writer_queue: default_writer_queue(),
                writer_interval_ms: default_writer_interval_ms(),
                writer_batch: default_writer_batch(),
                slot_reconcile_seconds: default_slot_reconcile_seconds(),
                refused_run_expiry_seconds: default_refused_run_expiry_seconds(),
                idle_full_visit_seconds: default_idle_full_visit_seconds(),
                dispatch_work_compare: default_dispatch_work_compare(),
                dispatch_work_source: DispatchWorkSource::PlainRead,
            },
            context: Context {
                max_context_bytes: 262144,
                model_profiles: BTreeMap::new(),
            },
            cache: Cache {
                document_budget_bytes: 67108864,
                context_budget_bytes: 16777216,
            },
            tools: Tools::default(),
            workflow: Workflow {
                retired_max_turns: None,
                retired_max_attempts: None,
                max_publication_bytes: 262144,
                modules: BTreeMap::new(),
            },
            revision_shadow: RevisionShadow::default(),
            diagnostics: Diagnostics::default(),
            scout: crate::tools::scout::Limits::default(),
        }
    }
}
impl<C: SchemaCatalog> Config<C> {
    pub fn policy(&self) -> Result<workflow::Policy> {
        workflow::Policy::resolve(Some(
            &serde_json::json!({"schema_version":1,"max_publication_bytes":self.workflow.max_publication_bytes,"modules":self.workflow.modules,"max_context_bytes":self.context.max_context_bytes}),
        ))
    }
    pub fn apply_policy(&mut self, p: &workflow::Policy) {
        self.context.max_context_bytes = p.max_context_bytes;
        self.workflow = Workflow {
            retired_max_turns: None,
            retired_max_attempts: None,
            max_publication_bytes: p.max_publication_bytes,
            modules: p.modules.clone(),
        };
    }
    pub fn validate(&self) -> Result<()> {
        self.policy()?;
        if self.scheduler.background_rescan_interval_ms == 0 {
            bail!("Background rescan interval must be positive");
        }
        if self.diagnostics.held_write_warn_ms > super::held_write::MAX_WARN_MS {
            bail!("Invalid held write warning threshold");
        }
        if self.diagnostics.dispatch_wait_warn_ms > super::dispatch_timing::MAX_WARN_MS {
            bail!("Invalid dispatch wait warning threshold");
        }
        if !self.revision_shadow.valid() {
            bail!("Invalid revision shadow sampling");
        }
        if let Err(what) = self.scout.validate() {
            bail!("Invalid Scout setting: {what}");
        }
        // MODEL-PROFILE-VALIDATION: reject invalid estimates before any provider call.
        for (key, p) in &self.context.model_profiles {
            if self.context.model_profiles.len() > 128
                || key.len() > 256
                || !key.contains('/')
                || p.context_tokens == 0
                || p.context_tokens > 10_000_000
                || p.output_reserve_tokens >= p.context_tokens
                || !(1..=8).contains(&p.bytes_per_token)
            {
                bail!("Invalid model budget profile");
            }
        }
        // BATCH-CONFIG-VALIDATION: unknown names and modes fail closed at startup.
        if !(1..=16).contains(&self.tools.max_parallel_calls)
            || self.tools.parallel_modes.len() > 64
            || !(1..=50).contains(&self.tools.scripts.max_steps)
            || !(1..=1000).contains(&self.tools.scripts.max_per_tree)
            || !(1..=1000).contains(&self.tools.scripts.max_saved)
        {
            bail!("Invalid parallel tool configuration");
        }
        // A mode for a tool that is not installed (for example a removed ability pack)
        // has no effect, so only the mode values are checked.
        if self
            .tools
            .parallel_modes
            .values()
            .any(|mode| !matches!(mode.as_str(), "concurrent" | "reject"))
        {
            bail!("Invalid parallel tool mode");
        }
        if self.schema_version != 2
            || self.scheduler.max_active_runs > 64
            || !(1..=64).contains(&self.scheduler.max_background_workers)
            || !(1..=256).contains(&self.scheduler.max_media_requests)
            || !(1..=1024).contains(&self.scheduler.max_attachment_reads)
            || !(1..=16).contains(&self.scheduler.step_parallelism)
            || self.scheduler.max_unresolved_runs == 0
            || self.scheduler.max_unresolved_runs < self.scheduler.max_active_runs
            || self.scheduler.max_unresolved_runs > 2000
            || !(10..=60000).contains(&self.scheduler.poll_interval_ms)
            || !(1000..=3600000).contains(&self.scheduler.recovery_interval_ms)
            || self.scheduler.drain_timeout_seconds > 1800
            || !(1..=crate::partition::MAX_LOOPS).contains(&self.scheduler.loops)
            || !(16..=65_536).contains(&self.scheduler.writer_queue)
            || !(1..=1_000).contains(&self.scheduler.writer_interval_ms)
            || !(1..=5_000).contains(&self.scheduler.writer_batch)
            || !(5..=3_600).contains(&self.scheduler.slot_reconcile_seconds)
            || !(60..=2_592_000).contains(&self.scheduler.refused_run_expiry_seconds)
            || self.scheduler.idle_full_visit_seconds > 3_600
            || self.cache.document_budget_bytes > 268435456
            || self.cache.context_budget_bytes > 67108864
        {
            bail!("Invalid loop runtime configuration");
        }
        Ok(())
    }
    /// Read and validate a runtime file: the live file for a relative path (last good kept on
    /// a broken edit), or exactly that file for an absolute path (test fixtures).
    pub fn read(path: &Path) -> Result<Self> {
        let parse = |bytes: &[u8]| -> Result<Self> {
            let mut value: serde_json::Value = serde_json::from_slice(bytes)?;
            // Schema 1's reserve was redundant. Preserve all other settings and reject unknown fields.
            if value["schema_version"] == 1 {
                value["schema_version"] = serde_json::json!(2);
                if let Some(c) = value["context"].as_object_mut() {
                    c.remove("summary_reserve_bytes");
                }
            }
            let c: Self = serde_json::from_value(value)?;
            c.validate()?;
            Ok(c)
        };
        webagent_configuration::live::parsed_path(path, 1024 * 1024, parse)
    }
    /// Write a fixture file; the live file is saved through the broker.
    pub fn persist(&self, path: &Path) -> Result<()> {
        self.validate()?;
        if path.is_relative() {
            bail!("The live runtime file is saved through the broker");
        }
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Config parent missing"))?;
        std::fs::create_dir_all(parent)?;
        let temp = parent.join(format!(".loop-runtime.{}.tmp", uuid::Uuid::new_v4()));
        let result = (|| -> Result<()> {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            f.write_all(&serde_json::to_vec_pretty(self)?)?;
            f.sync_all()?;
            std::fs::rename(&temp, path)?;
            webagent_platform::sync_dir(parent)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(temp);
        }
        result
    }
    /// The live runtime configuration and its checkout-relative path.
    pub fn live() -> Result<(Self, PathBuf)> {
        let path = PathBuf::from(LIVE);
        Ok((Self::read(&path)?, path))
    }
}

#[cfg(test)]
mod dispatch_work_compare_tests {
    /// The comparison is on unless the file turns it off.
    #[test]
    fn the_comparison_is_on_by_default_and_can_be_turned_off() {
        let base = serde_json::json!({"max_unresolved_runs": 200, "poll_interval_ms": 300,
            "recovery_interval_ms": 10000});
        let read = |value: serde_json::Value| {
            serde_json::from_value::<super::Scheduler>(value)
                .unwrap()
                .dispatch_work_compare
        };
        assert!(read(base.clone()));
        let mut off = base;
        off["dispatch_work_compare"] = serde_json::json!(false);
        assert!(!read(off));
    }

    /// The visit source is the plain read unless the file names the table.
    #[test]
    fn the_visit_source_is_the_plain_read_unless_the_file_names_the_table() {
        use super::DispatchWorkSource::{PlainRead, Table};
        let read = |source: Option<&str>| {
            let mut value = serde_json::json!({"max_unresolved_runs": 200,
                "poll_interval_ms": 300, "recovery_interval_ms": 10000});
            if let Some(source) = source {
                value["dispatch_work_source"] = serde_json::json!(source);
            }
            serde_json::from_value::<super::Scheduler>(value).map(|s| s.dispatch_work_source)
        };
        assert_eq!(read(None).unwrap(), PlainRead);
        assert_eq!(read(Some("plain_read")).unwrap(), PlainRead);
        assert_eq!(read(Some("table")).unwrap(), Table);
        assert!(read(Some("tabel")).is_err());
    }
}
