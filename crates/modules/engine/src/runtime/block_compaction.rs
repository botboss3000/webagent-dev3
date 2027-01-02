//! Block compaction for the dedicated-Compaction fold: when the history to fold does not fit
//! the Compaction model's window, summarize it in blocks (concurrently), merge the block
//! summaries, and fall back to the running model for blocks every Compaction model failed.
//! The splitting is pure (`context_compaction::blocks`); this file owns only the calls.
use super::failure::response_start;
use super::ports::*;
use super::{background_compaction, config, models::ModelRecords, speakers, Runtime};
use crate::context::abilities::Catalog;
use crate::ports::{AdmissionEffects, ChatEffects, NotificationEffects, ToolJournal, UsageEffects};
use crate::{context_compaction, provider};
use anyhow::{anyhow, Result};
use context_compaction::blocks::{self, Block};
use futures_util::StreamExt;
use serde_json::{json, Value};
use sqlx::SqlitePool;
use std::collections::HashSet;
use std::time::Duration;
use tokio_util::sync::CancellationToken;
use webagent_models::catalog_switch::CatalogBlocked;

/// Block summaries in flight at once for one fold.
const CONCURRENT_BLOCKS: usize = 4;

/// Bytes of request `selection` can take for a summary: the app's ceilings, and the model's window
/// less the reply, at the fewest bytes per token known for it or measured in this chat. The
/// app's own ceiling counts four bytes per token, which lets a request far past the window through.
pub(super) fn summary_ceiling(
    context: &config::Context,
    selection: &provider::ProviderSelection,
    config: &context_compaction::Config,
    max_context_bytes: usize,
) -> Result<usize> {
    use webagent_models::{compaction::CAUTIOUS_BYTES_PER_TOKEN, providers};
    let ceiling = context.ceiling(selection)?.min(max_context_bytes);
    let Some(window) = window(selection) else {
        return Ok(ceiling);
    };
    let known = providers::characters_per_token(selection.provider, &selection.model)?;
    let ratio = match (known, config.bytes_per_token) {
        (Some(known), Some(measured)) => known.min(measured),
        (Some(ratio), None) | (None, Some(ratio)) => ratio,
        (None, None) => CAUTIOUS_BYTES_PER_TOKEN,
    };
    Ok(ceiling.min(window_bytes(window, ratio, config)))
}

/// The model's published window in tokens, if known.
fn window(selection: &provider::ProviderSelection) -> Option<usize> {
    webagent_models::providers::context_limit(selection.provider, &selection.model)
        .map(|limit| limit.full.unwrap_or(limit.tokens))
}

/// Request bytes a window of `window` tokens takes beside the summary reply.
fn window_bytes(window: usize, ratio: f64, config: &context_compaction::Config) -> usize {
    let room = window
        .saturating_sub(reply_tokens(config, Some(window)))
        .saturating_sub(8_192);
    (room as f64 * ratio) as usize
}

/// Prompt bytes within `ceiling` after the instructions and a margin. A ceiling taken from a
/// known window already leaves out the reply; the app's own does not.
pub(super) fn prompt_budget(
    ceiling: usize,
    instructions: usize,
    selection: &provider::ProviderSelection,
    config: &context_compaction::Config,
) -> usize {
    let reply = match window(selection) {
        Some(_) => 0,
        None => config.token_bytes(config.summary_tokens),
    };
    budget_within(ceiling, instructions, reply)
}

fn budget_within(ceiling: usize, instructions: usize, reply: usize) -> usize {
    ceiling
        .saturating_sub(instructions)
        .saturating_sub(reply)
        .saturating_sub(8_192)
        .saturating_mul(85)
        / 100
}

/// Tokens a summary reply of `selection` may take.
pub(super) fn summary_output(
    config: &context_compaction::Config,
    selection: &provider::ProviderSelection,
) -> usize {
    reply_tokens(config, window(selection))
}

/// At most a quarter of the window, so a small one keeps room for the source.
fn reply_tokens(config: &context_compaction::Config, window: Option<usize>) -> usize {
    (config.max_summary_bytes / 4)
        .min(window.map_or(usize::MAX, |window| window / 4))
        .clamp(1_024, 65_536)
}

/// One model a blocked fold may call: a Compaction candidate, or the running model.
#[derive(Clone)]
pub(super) struct BlockModel {
    /// The run view its credentials and authorization are checked against.
    pub run: Value,
    pub selection: provider::ProviderSelection,
    pub entry_id: String,
    pub effort: Option<String>,
}

/// One summary call of a blocked fold, kept for the run's activity rows and usage.
pub(super) struct BlockAttempt {
    pub model: String,
    pub entry_id: String,
    pub connection_owner_id: String,
    /// The model is a catalog model (`usage_ledger::catalog_entry`).
    pub catalog: bool,
    /// Position fields for the chat's row: `block`/`blocks`, or `merge`.
    pub label: Value,
    pub input_bytes: usize,
    pub response: Result<Value, String>,
    pub summary: Option<String>,
    /// Set when the app's own database failed the call: no model is to blame.
    pub database: Option<anyhow::Error>,
    /// Set when the payer's catalog switch refused the call: nothing was sent.
    pub blocked: Option<CatalogBlocked>,
}

/// The refusal a failed summary ends with when the catalog switch refused every call of it that
/// failed; earlier blocks may have been answered.
fn all_blocked(attempts: &[BlockAttempt]) -> Option<&CatalogBlocked> {
    let mut failed = attempts.iter().filter(|attempt| attempt.response.is_err());
    let first = failed.next()?.blocked.as_ref()?;
    failed
        .all(|attempt| attempt.blocked.is_some())
        .then_some(first)
}

/// Makes `run`, whose blocked summary failed, wait for its payer's catalog models when their
/// switch alone stopped it ([`all_blocked`]), instead of naming models that were never asked.
pub(super) async fn wait_if_blocked(
    pool: &SqlitePool,
    account: &str,
    run: &mut Value,
    attempts: &[BlockAttempt],
) -> Result<()> {
    if let Some(blocked) = all_blocked(attempts) {
        crate::balance_wait::wait_for(pool, account, run, &blocked.clone().error()).await?;
    }
    Ok(())
}

/// Whether the answered calls of a blocked fold, which count as one, are left out of the
/// requester's daily calls: charged catalog models wrote them all.
pub(super) fn all_paid(attempts: &[BlockAttempt], charged: bool) -> bool {
    charged
        && attempts
            .iter()
            .all(|attempt| attempt.response.is_err() || attempt.catalog)
}

/// What the fold needs to size and render its blocks.
pub(super) struct BlockFold<'a> {
    pub plan: &'a context_compaction::Plan,
    /// The summarized items (after the plan's leading blocks), with restored outputs.
    pub items: &'a [Value],
    pub config: &'a context_compaction::Config,
    pub context: &'a config::Context,
    pub max_context_bytes: usize,
    pub instructions: &'a str,
    pub sid: &'a str,
    /// Call ids of unsettled improvement reports' evidence, kept whole like critical calls.
    pub retained: &'a [String],
    /// The user's note for Compact now with a note: added to every block and merge prompt.
    pub focus: Option<&'a str>,
    /// The most bytes a block may hold, whatever the model's window: half of a request the
    /// provider refused for its size or answered only in part.
    pub max_block_bytes: Option<usize>,
}

impl BlockFold<'_> {
    /// `prompt` with the user's focus; the prompt writing the final block of a whole-session
    /// summary also says it replaces every earlier block, and messages of several people keep
    /// their names.
    fn framed(&self, prompt: String, last: bool) -> String {
        let prompt = if self.plan.whole && last {
            prompt + background_compaction::WHOLE_SESSION
        } else {
            prompt
        };
        let prompt = speakers::keep_names(prompt, self.items);
        background_compaction::with_focus(prompt, self.focus)
    }
    /// Prompt bytes `selection` can take: its ceiling less instructions, the summary
    /// output and a margin, as the single-call path computes it.
    pub fn budget(&self, selection: &provider::ProviderSelection) -> Result<usize> {
        let ceiling =
            summary_ceiling(self.context, selection, self.config, self.max_context_bytes)?;
        Ok(prompt_budget(
            ceiling,
            self.instructions.len(),
            selection,
            self.config,
        ))
    }

    /// Source bytes one block may hold for `selection`: its budget less the prompt framing.
    fn source_budget(&self, selection: &provider::ProviderSelection) -> Result<usize> {
        let empty = Block {
            start: 0,
            end: 0,
            items: Vec::new(),
        };
        let framing = self
            .framed(self.config.block_prompt_for(self.plan, &empty, 0, 1)?, true)
            .len()
            + 64;
        let budget = self
            .budget(selection)?
            .min(self.max_block_bytes.unwrap_or(usize::MAX));
        Ok(budget.saturating_sub(framing).max(1_024))
    }

    /// Call ids of ledgered tool calls (`record` `ledger` or above) in the items, and of unsettled improvement reports'
    /// evidence: their steps are never trimmed.
    fn critical_calls(&self) -> HashSet<String> {
        let retained = self.retained.iter().cloned();
        self.items
            .iter()
            .filter(|item| item["type"] == "function_call")
            .filter(|item| {
                item["name"]
                    .as_str()
                    .and_then(webagent_abilities::tool_definitions::get)
                    .is_some_and(|tool| tool.ledgered)
            })
            .filter_map(|item| item["call_id"].as_str().map(str::to_owned))
            .chain(retained)
            .collect()
    }

    fn split(&self, items: &[Value], budget: usize) -> Result<Vec<Block>> {
        let critical = self.critical_calls();
        blocks::split(items, budget, |item| {
            item["call_id"]
                .as_str()
                .is_some_and(|id| critical.contains(id))
        })
    }
}

/// A block's place in the joined result: the items it covers and its summary, if any.
struct Piece {
    start: usize,
    end: usize,
    summary: Option<String>,
}

/// Consecutive failed pieces joined into spans of item ranges.
fn failed_spans(pieces: &[Piece]) -> Vec<(usize, usize)> {
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for piece in pieces.iter().filter(|piece| piece.summary.is_none()) {
        match spans.last_mut() {
            Some(span) if span.1 == piece.start => span.1 = piece.end,
            _ => spans.push((piece.start, piece.end)),
        }
    }
    spans
}

/// Replace each failed span with the running model's block summaries, in order; `None`
/// when any of those failed too.
fn join_pieces(
    pieces: Vec<Piece>,
    spans: Vec<(usize, Vec<Option<String>>)>,
) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut spans = spans.into_iter().peekable();
    for piece in pieces {
        match piece.summary {
            Some(summary) => out.push(summary),
            None => {
                // A span's summaries go in at its first failed piece.
                if spans.peek().is_some_and(|(start, _)| *start == piece.start) {
                    let (_, summaries) = spans.next()?;
                    for summary in summaries {
                        out.push(summary?);
                    }
                }
            }
        }
    }
    Some(out)
}

/// The provider session a summary call runs in. A bridge gets one of its own: in the chat's, its
/// harness would lose the chat's state and the tool calls of a reply in progress. `slot` tells
/// calls in flight together apart; later calls reuse the few names, as a harness may keep a
/// server per session. The name is a folder on the bridge computer, so it has no `:`.
/// Elsewhere the chat's id stays the prompt cache key.
pub(super) fn summary_session(
    sid: &str,
    selection: &provider::ProviderSelection,
    slot: usize,
) -> String {
    if selection.provider.is_bridge() {
        format!("{sid}-summary-{slot}")
    } else {
        sid.to_owned()
    }
}

/// Whether `summaries` is one summary that `apply_summary` accepts at `limit` bytes.
fn fits(summaries: &[String], limit: usize) -> bool {
    matches!(summaries, [summary] if summary.trim().len() <= limit)
}

impl<
        S: ScopedStorage
            + ModelRecords
            + ToolJournal
            + ChatEffects
            + AdmissionEffects
            + NotificationEffects
            + UsageEffects
            + RunObservation
            + RunPresentation,
        C: config::SchemaCatalog,
        B: Catalog,
        A: super::actions::Actions<S> + Clone + PartialEq,
        H: ChatAuthority<S>,
        M: ModuleBindings<S>,
        X: AgentPolicy<S>
            + NativePolicy
            + CredentialBindings<S>
            + SkillSources<S>
            + PromptSlots<S>
            + MainGuidance<S>
            + ModelDiagnostics<S>
            + InstallationAccess<S>
            + ContextDiagnostics<S>
            + ProviderUsage
            + StartupPolicy<S>
            + FollowupQueue<S>
            + super::native::NativeDispatch<S, C, B, H::Binding>,
    > Runtime<S, C, B, A, H, M, X>
{
    /// The blocked fold of `fold`'s items: blocks on the Compaction models in order, failed
    /// blocks re-blocked to the running model, then the merge. Returns every call made and
    /// the summary, `None` when the running model failed too.
    pub(super) async fn block_fold(
        app: &Self,
        fold: &BlockFold<'_>,
        compaction: &[BlockModel],
        running: &BlockModel,
        cancel: &CancellationToken,
    ) -> Result<(Vec<BlockAttempt>, Option<String>)> {
        let first = compaction
            .first()
            .ok_or_else(|| anyhow!("No Compaction model"))?;
        let blocks = fold.split(fold.items, fold.source_budget(&first.selection)?)?;
        let (mut attempts, pieces) =
            Self::summarize_blocks(app, fold, &blocks, compaction, cancel).await?;
        // Failed blocks go to the running model as one span per run of failures, re-blocked
        // to its own (usually larger) window.
        let running_budget = fold.source_budget(&running.selection)?;
        let mut spans = Vec::new();
        for (start, end) in failed_spans(&pieces) {
            let blocks = fold.split(&fold.items[start..end], running_budget)?;
            let blocks: Vec<Block> = blocks
                .into_iter()
                .map(|mut block| {
                    block.start += start;
                    block.end += start;
                    block
                })
                .collect();
            let (more, done) =
                Self::summarize_blocks(app, fold, &blocks, std::slice::from_ref(running), cancel)
                    .await?;
            attempts.extend(more);
            spans.push((start, done.into_iter().map(|piece| piece.summary).collect()));
        }
        let Some(summaries) = join_pieces(pieces, spans) else {
            return Ok((attempts, None));
        };
        // Merge in order: the Compaction models, then the running model.
        let mut merge_models: Vec<&BlockModel> = compaction.iter().collect();
        merge_models.push(running);
        let (more, summary) =
            Self::merge_or_shorten(app, fold, &merge_models, summaries, cancel).await;
        attempts.extend(more);
        Ok((attempts, summary))
    }

    /// `summaries` as one summary. One that is still over what the plan's block may hold,
    /// merged or single, is shortened again, a bounded number of times. `None` when every
    /// model failed; a summary still too long is returned as it is.
    pub(super) async fn merge_or_shorten(
        app: &Self,
        fold: &BlockFold<'_>,
        models: &[&BlockModel],
        mut summaries: Vec<String>,
        cancel: &CancellationToken,
    ) -> (Vec<BlockAttempt>, Option<String>) {
        let limit = fold.plan.summary_limit();
        let mut attempts = Vec::new();
        for round in 0..blocks::MAX_MERGE_ROUNDS {
            if fits(&summaries, limit) {
                break;
            }
            let prompt = fold.framed(fold.config.merge_prompt(&summaries, limit), true);
            let label = json!({"merge": round + 1, "parts": summaries.len()});
            let (more, result) =
                Self::try_models(app, fold, models, prompt, label, 0, cancel).await;
            attempts.extend(more);
            let Some(result) = result else {
                return (attempts, None);
            };
            summaries = vec![result];
        }
        (attempts, summaries.pop())
    }

    /// Summarize `blocks` concurrently, each on `models` in order until one succeeds.
    async fn summarize_blocks(
        app: &Self,
        fold: &BlockFold<'_>,
        blocks: &[Block],
        models: &[BlockModel],
        cancel: &CancellationToken,
    ) -> Result<(Vec<BlockAttempt>, Vec<Piece>)> {
        let count = blocks.len();
        let models: Vec<&BlockModel> = models.iter().collect();
        let prompts = blocks
            .iter()
            .enumerate()
            .map(|(index, block)| {
                let prompt = fold
                    .config
                    .block_prompt_for(fold.plan, block, index, count)?;
                Ok(fold.framed(prompt, count == 1))
            })
            .collect::<Result<Vec<_>>>()?;
        let results: Vec<_> =
            futures_util::stream::iter(prompts.into_iter().enumerate().map(|(index, prompt)| {
                let label = json!({"block": index + 1, "blocks": count});
                // At most `CONCURRENT_BLOCKS` neighbours are in flight, so their slots differ.
                let slot = index % CONCURRENT_BLOCKS;
                Self::try_models(app, fold, &models, prompt, label, slot, cancel)
            }))
            .buffered(CONCURRENT_BLOCKS)
            .collect()
            .await;
        let mut attempts = Vec::new();
        let mut pieces = Vec::new();
        for (block, (more, summary)) in blocks.iter().zip(results) {
            attempts.extend(more);
            pieces.push(Piece {
                start: block.start,
                end: block.end,
                summary,
            });
        }
        Ok((attempts, pieces))
    }

    /// `prompt` on each of `models` in order until one returns a summary.
    async fn try_models(
        app: &Self,
        fold: &BlockFold<'_>,
        models: &[&BlockModel],
        prompt: String,
        label: Value,
        slot: usize,
        cancel: &CancellationToken,
    ) -> (Vec<BlockAttempt>, Option<String>) {
        let mut attempts = Vec::new();
        for model in models {
            if cancel.is_cancelled() {
                break;
            }
            let response = Self::block_call(app, fold, model, &prompt, slot, cancel).await;
            let summary = response
                .as_ref()
                .ok()
                .and_then(background_compaction::summary_text)
                .filter(|text| !text.trim().is_empty());
            let mut database = None;
            let refusal = response.as_ref().err().and_then(CatalogBlocked::in_error);
            let blocked = refusal.cloned();
            let response = match (response, &summary) {
                (Err(error), _) if webagent_storage::fault::database(&error) => {
                    let text = error.to_string();
                    database = Some(error);
                    Err(text)
                }
                (Ok(value), Some(_)) => Ok(value),
                (Ok(_), None) => Err("The summary was empty or called a tool".to_owned()),
                (Err(error), _) => Err(error.to_string()),
            };
            attempts.push(BlockAttempt {
                model: model.selection.model.clone(),
                entry_id: model.entry_id.clone(),
                connection_owner_id: crate::usage_ledger::connection_owner(
                    &model.run,
                    &model.entry_id,
                ),
                catalog: crate::usage_ledger::catalog_entry(&model.run, &model.entry_id),
                label: label.clone(),
                input_bytes: prompt.len(),
                response,
                summary: summary.clone(),
                database,
                blocked,
            });
            // Another model would meet the same database.
            if summary.is_some() || attempts.last().is_some_and(|a| a.database.is_some()) {
                return (attempts, summary);
            }
        }
        (attempts, None)
    }

    /// One summary call on `model`, with the same authorization, credentials, output cap
    /// and time limit as the single-call fold.
    async fn block_call(
        app: &Self,
        fold: &BlockFold<'_>,
        model: &BlockModel,
        prompt: &str,
        slot: usize,
        cancel: &CancellationToken,
    ) -> Result<Value> {
        if !app.run_model_grant(&model.run).await? {
            return Err(anyhow!("Access changed before model dispatch"));
        }
        let config = fold.config;
        let cap = super::run::output_allowance(
            &model.selection,
            super::run::tokens_for(prompt.len(), config),
            summary_output(config, &model.selection),
        );
        let input = vec![json!({"role":"user","content":prompt})];
        let session = summary_session(fold.sid, &model.selection, slot);
        let time_limit = config.summary_timeout_seconds;
        let mut receipt = None;
        let response = tokio::time::timeout(Duration::from_secs(time_limit), async {
            let prepared = provider::CallDraft::new(
                &model.selection,
                input,
                Vec::new(),
                &session,
                fold.instructions,
            )
            .with_fresh_history()
            .with_reasoning_effort(model.effort.as_deref())
            .with_output_cap(Some(cap))
            .prepare(
                crate::ports::AgentMetadata::root(app.store.records()),
                cancel,
            )
            .await?;
            let tokens = app.tokens_for(&model.selection, &model.run).await?;
            let ready = prepared
                .bind_credentials(&tokens, cancel)?
                .with_response_start(response_start(&model.run));
            receipt = Some(ready.receipt());
            let (sender, mut receiver) = tokio::sync::mpsc::channel::<String>(32);
            let drain = tokio::spawn(async move { while receiver.recv().await.is_some() {} });
            let response = app.provider.dispatch(ready, sender, cancel.clone()).await;
            let _ = drain.await;
            response
        })
        .await
        .unwrap_or_else(|_| Err(super::run::summary_timed_out(time_limit)));
        let id = model.run["id"].as_str().unwrap_or("");
        Self::settle_summary_call(app, id, cancel, receipt).await;
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn piece(start: usize, end: usize, summary: Option<&str>) -> Piece {
        Piece {
            start,
            end,
            summary: summary.map(str::to_owned),
        }
    }

    /// Consecutive failed blocks join into one span; successes split spans.
    /// A small window keeps room for the source: its reply takes at most a quarter of it.
    #[test]
    fn a_small_window_still_holds_a_useful_block() {
        let mut config = context_compaction::Config::read(std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../context/fixtures/context-compaction.json"
        )))
        .unwrap();
        config.max_summary_bytes = 65_536;
        assert_eq!(reply_tokens(&config, Some(32_768)), 8_192);
        assert_eq!(reply_tokens(&config, Some(1_000_000)), 16_384);
        assert_eq!(reply_tokens(&config, None), 16_384);
        let small = budget_within(window_bytes(32_768, 2.0, &config), 2_000, 0);
        assert!(small > 16_000, "{small}");
    }

    #[test]
    fn consecutive_failures_join_into_spans() {
        let pieces = vec![
            piece(0, 3, Some("a")),
            piece(3, 5, None),
            piece(5, 9, None),
            piece(9, 12, Some("b")),
            piece(12, 14, None),
        ];
        assert_eq!(failed_spans(&pieces), vec![(3, 9), (12, 14)]);
    }

    /// Successful blocks are kept and the running model's span summaries go in their place.
    #[test]
    fn partial_failure_keeps_successes_in_order() {
        let pieces = vec![
            piece(0, 3, Some("a")),
            piece(3, 5, None),
            piece(5, 9, None),
            piece(9, 12, Some("d")),
        ];
        let spans = vec![(3, vec![Some("b".to_owned()), Some("c".to_owned())])];
        assert_eq!(
            join_pieces(pieces, spans),
            Some(vec!["a".into(), "b".into(), "c".into(), "d".into()])
        );
    }

    /// Several summaries are merged, and one over the limit is shortened, also when only one
    /// block was summarized.
    #[test]
    fn only_one_summary_within_the_limit_fits() {
        assert!(fits(&["1234 \n".into()], 4));
        assert!(!fits(&["12345".into()], 4));
        assert!(!fits(&["1".into(), "2".into()], 4));
    }

    /// Every block failed: the running model's re-blocked summaries are the whole result,
    /// and a failure there fails the fold.
    #[test]
    fn total_failure_uses_running_model_or_fails() {
        let pieces = || vec![piece(0, 4, None), piece(4, 8, None)];
        assert_eq!(failed_spans(&pieces()), vec![(0, 8)]);
        let ok = vec![(0, vec![Some("all".to_owned())])];
        assert_eq!(join_pieces(pieces(), ok), Some(vec!["all".into()]));
        let failed = vec![(0, vec![Some("x".to_owned()), None])];
        assert_eq!(join_pieces(pieces(), failed), None);
    }

    use webagent_models::catalog_switch::CatalogReason;

    fn attempt(response: Result<Value, String>, catalog: bool, blocked: bool) -> BlockAttempt {
        BlockAttempt {
            model: "m".into(),
            entry_id: "m".into(),
            connection_owner_id: "owner".into(),
            catalog,
            label: Value::Null,
            input_bytes: 1,
            response,
            summary: None,
            database: None,
            blocked: blocked.then(|| CatalogBlocked {
                owner: true,
                reason: CatalogReason::UsedUp,
                payer: "owner".into(),
                above_free: false,
            }),
        }
    }

    /// A fold the switch stopped waits, also when some blocks were answered before it went off or
    /// only the merge was refused; one a provider failed keeps its own pause.
    #[tokio::test]
    async fn a_fold_waits_when_every_failed_call_was_refused() {
        let pool = SqlitePool::connect("sqlite::memory:").await.unwrap();
        crate::balance_wait::schema(&pool).await.unwrap();
        let ok = || attempt(Ok(json!({})), true, false);
        let blocked = || attempt(Err("refused".into()), true, true);
        let failed = || attempt(Err("timeout".into()), true, false);
        for (id, attempts, waits) in [
            ("answered", vec![ok(), blocked(), blocked()], true),
            ("all", vec![blocked(), blocked()], true),
            ("mixed", vec![blocked(), failed()], false),
            ("failed", vec![ok(), failed()], false),
            ("none", vec![], false),
        ] {
            let mut run = json!({"id":id,"agent_id":"a","status":"paused","error":"Fold failed"});
            wait_if_blocked(&pool, "chatter", &mut run, &attempts)
                .await
                .unwrap();
            assert_eq!(run["status"], "paused", "{id}");
            assert_eq!(crate::balance_wait::waiting(&run).is_some(), waits, "{id}");
            assert_eq!(run["error"] == "Fold failed", !waits, "{id}");
            let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM balance_waits WHERE run_id=?")
                .bind(id)
                .fetch_one(&pool)
                .await
                .unwrap();
            assert_eq!(rows == 1, waits, "{id}");
        }
    }

    /// Only the answered calls decide whether the fold is one of the requester's daily calls.
    #[test]
    fn a_fold_is_left_out_of_the_daily_calls_by_its_answered_calls() {
        let ok = |catalog| attempt(Ok(json!({})), catalog, false);
        let refused = attempt(Err("refused".into()), false, true);
        let mut attempts = vec![ok(true), refused];
        assert!(all_paid(&attempts, true));
        assert!(!all_paid(&attempts, false), "nobody is charged");
        attempts.push(ok(false));
        assert!(
            !all_paid(&attempts, true),
            "the owner's own model wrote one"
        );
    }
}
