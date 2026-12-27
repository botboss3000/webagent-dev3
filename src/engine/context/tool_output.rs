//! Root compatibility for Engine-owned lifetime and duplicate result context.
#[cfg(test)]
use crate::store::StoreRootExt;
#[cfg(test)]
use crate::*;
#[cfg(test)]
use webagent_engine::context::retention::fixture_record_dedup_origin as record_dedup_origin;
pub use webagent_engine::context::retention::*;
#[cfg(test)]
pub async fn dedup_prepare(
    app: &crate::App,
    run: &mut Value,
    preview_bytes: usize,
    cancel: &tokio_util::sync::CancellationToken,
) -> Result<Vec<Value>> {
    app.engine().dedup_prepare(run, preview_bytes, cancel).await
}
#[cfg(test)]
pub async fn pause_dedup(app: &crate::App, run: &mut Value, error: &anyhow::Error) -> Result<()> {
    app.engine().pause_dedup(run, error).await
}
#[cfg(test)]
mod dedup_tests {
    use super::*;
    #[tokio::test]
    async fn lifetime_policy_is_disabled_by_the_shipped_live_file() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let policy = effective((&app.store), "shared_default").await.unwrap();
        assert!(!policy.enabled);
        // The duplicate-result placeholder is a required live prompt file.
        assert!(!dedup_template(&app.store.root).unwrap().is_empty());
    }
    #[test]
    fn allowlist_is_explicit_and_does_not_grant_permission() {
        assert!(dedup_included(&json!({}), "file_read"));
        assert!(!dedup_included(&json!({}), "file_write"));
        assert!(!dedup_included(
            &json!({"tool_result_deduplication":{"file_read":false}}),
            "file_read"
        ));
        assert!(dedup_included(
            &json!({"tool_result_deduplication":{"file_write":true}}),
            "file_write"
        ));
    }

    async fn journal(app: &crate::App, run: &mut Value, id: &str, path: &str, body: &Value) {
        let call = json!({"type":"function_call","call_id":id,"name":"file_read","arguments":json!({"path":path}).to_string()});
        run["input"].as_array_mut().unwrap().push(call.clone());
        app.store
            .save_run(run, "model_output", &json!({"output":[call.clone()]}))
            .await
            .unwrap();
        record_dedup_origin(run, &call, body).unwrap();
        run["input"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"function_call_output","call_id":id,"output":body.to_string()}));
        app.store
            .save_run(run, "tool_result", &json!({}))
            .await
            .unwrap();
    }
    /// A load_skill result carries the skill text the instructions leave out, so it stays
    /// whole however long; an ordinary result of the same size is cut to the preview.
    #[tokio::test]
    async fn loaded_skill_results_are_never_cut_to_the_preview() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let rid = crate::runtime_tests::queued(&app, &sid).await;
        let mut run = app.run(&rid).await.unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        let text = "skill line\n".repeat(2000);
        let mut bodies = Vec::new();
        for (turn, name) in ["load_skill", "get_time"].into_iter().enumerate() {
            run["turns"] = json!(turn + 1);
            let id = format!("long-{name}");
            let call = json!({"type":"function_call","call_id":id,"name":name,"arguments":"{}"});
            run["input"].as_array_mut().unwrap().push(call.clone());
            app.store
                .save_run(&mut run, "model_output", &json!({"output":[call]}))
                .await
                .unwrap();
            run["pending"] = json!({"call_id":id});
            let body = json!({"status":"loaded","text":text});
            record(&mut run, &body).unwrap();
            run["input"].as_array_mut().unwrap().push(
                json!({"type":"function_call_output","call_id":id,"output":body.to_string()}),
            );
            app.store
                .save_run(&mut run, "tool_result", &json!({}))
                .await
                .unwrap();
            bodies.push(body.to_string());
        }
        let projected = dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        let output = |id: &str| {
            projected
                .iter()
                .find(|item| item["type"] == "function_call_output" && item["call_id"] == id)
                .unwrap()["output"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(output("long-load_skill"), bodies[0]);
        assert!(output("long-get_time").len() < bodies[1].len());
    }
    /// Overwrite call `id`'s stored result as history retention does.
    async fn store_trim(app: &crate::App, sid: &str, rid: &str, id: &str, output: Value) {
        let item = json!({"type":"function_call_output","call_id":id,"output":output});
        sqlx::query("UPDATE interactions SET item=? WHERE session_id=? AND run_id=? AND step=?")
            .bind(app.store.encode_user_record(&item).unwrap())
            .bind(sid)
            .bind(rid)
            .bind(format!("tool:{id}"))
            .execute(&app.store.pool)
            .await
            .unwrap();
    }
    /// History retention trims a stored original the conversation may still show as a preview:
    /// the preview stands in when the trim records this original's fingerprint (or predates
    /// fingerprints), and a trim of some other output still fails verification.
    #[tokio::test]
    async fn trimmed_originals_keep_their_preview_and_mismatched_trims_still_pause() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let rid = crate::runtime_tests::queued(&app, &sid).await;
        let mut run = app.run(&rid).await.unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        run["turns"] = json!(1);
        let id = "trimmed-call";
        let call = json!({"type":"function_call","call_id":id,"name":"get_time","arguments":"{}"});
        run["input"].as_array_mut().unwrap().push(call.clone());
        app.store
            .save_run(&mut run, "model_output", &json!({"output":[call]}))
            .await
            .unwrap();
        run["pending"] = json!({"call_id":id});
        let result = json!({"status":"ok","output":"tick\n".repeat(4000)});
        let body = result.to_string();
        record(&mut run, &result).unwrap();
        run["input"]
            .as_array_mut()
            .unwrap()
            .push(json!({"type":"function_call_output","call_id":id,"output":body}));
        app.store
            .save_run(&mut run, "tool_result", &json!({}))
            .await
            .unwrap();
        dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        // The conversation now carries a shortened copy and retention trimmed the original.
        let preview = "[preview of the clock output]";
        for item in run["input"].as_array_mut().unwrap() {
            if item["type"] == "function_call_output" && item["call_id"] == id {
                item["output"] = json!(preview);
            }
        }
        let rule = webagent_abilities::tool_retention::Retention::default();
        let trimmed = webagent_abilities::tool_retention::trimmed_output(
            &rule,
            webagent_abilities::tool_retention::OutputLevel::Disposable,
            &json!(body),
        )
        .unwrap();
        let paused = run.clone();
        let mut forged: Value = serde_json::from_str(trimmed.as_str().unwrap()).unwrap();
        forged["original_sha256"] = json!("0".repeat(64));
        store_trim(&app, &sid, &rid, id, json!(forged.to_string())).await;
        assert!(dedup_prepare(&app, &mut run, 8192, &cancel).await.is_err());
        run = paused;
        store_trim(&app, &sid, &rid, id, trimmed).await;
        let projected = dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        let shown = projected
            .iter()
            .find(|item| item["type"] == "function_call_output" && item["call_id"] == id)
            .unwrap();
        assert_eq!(shown["output"], preview);
        assert_eq!(
            run["tool_result_projection"]["origins"][id]["previewed"],
            true
        );
        // The origin now fingerprints the preview, so the next call needs no stored original.
        dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
    }
    /// Native control pending state has no name; retain exact identity and recover old paused runs safely.
    #[tokio::test]
    async fn native_control_provenance_uses_recorded_calls_and_recovers_null_names() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let rid = crate::runtime_tests::queued(&app, &sid).await;
        let mut run = app.run(&rid).await.unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        for (turn, name) in ["set_execution_mode", "publish_main_message"]
            .into_iter()
            .enumerate()
        {
            run["turns"] = json!(turn + 1);
            let id = format!("native-{name}");
            let call = json!({"type":"function_call","call_id":id,"name":name,"arguments":"{}"});
            run["input"].as_array_mut().unwrap().push(call.clone());
            app.store
                .save_run(&mut run, "model_output", &json!({"output":[call]}))
                .await
                .unwrap();
            run["pending"] = json!({"call_id":id});
            let body = json!({"status":"ok","output":"Native control recorded"});
            record(&mut run, &body).unwrap();
            assert_eq!(run["tool_result_projection"]["origins"][&id]["tool"], name);
            run["input"].as_array_mut().unwrap().push(
                json!({"type":"function_call_output","call_id":id,"output":body.to_string()}),
            );
            app.store
                .save_run(&mut run, "tool_result", &json!({}))
                .await
                .unwrap();
            let projected = dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
            assert_eq!(projected.last().unwrap()["output"], body.to_string());
            assert_eq!(
                app.store
                    .tool_result(&sid, &rid, &id)
                    .await
                    .unwrap()
                    .unwrap()["output"],
                body.to_string()
            );
            // Simulate the already-deployed defect in a persisted run, then resume it.
            run["tool_result_projection"]["origins"][&id]["tool"] = Value::Null;
            app.save(&mut run).await.unwrap();
            run = app.run(&rid).await.unwrap();
            let recovered = dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
            assert_eq!(recovered, projected);
            assert_eq!(run["tool_result_projection"]["origins"][&id]["tool"], name);
            let valid = run.clone();
            run["tool_result_projection"]["origins"][&id]["tool"] = json!("file_write");
            assert!(dedup_prepare(&app, &mut run, 8192, &cancel).await.is_err());
            run = valid.clone();
            run["tool_result_projection"]["origins"][&id]["tool"] = Value::Null;
            run["tool_result_projection"]["origins"][&id]["sha256"] = json!("0".repeat(64));
            assert!(dedup_prepare(&app, &mut run, 8192, &cancel).await.is_err());
            run = valid.clone();
            run["tool_result_projection"]["origins"][&id]["tool"] = Value::Null;
            run["input"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|item| item["type"] == "function_call" && item["call_id"] == id)
                .unwrap()["name"] = json!("file_write");
            assert!(dedup_prepare(&app, &mut run, 8192, &cancel).await.is_err());
            run = valid;
        }
    }

    /// #503: a new run takes the chat's list from the record of its own, where the last run's
    /// saves put it; a record the session's mark does not name is not used.
    #[tokio::test]
    async fn a_new_run_reads_the_list_from_its_own_record() {
        use webagent_engine::context::projection::{record_key, FIELD, MARK};
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let rid = crate::runtime_tests::queued(&app, &sid).await;
        let mut run = app.run(&rid).await.unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        let body = json!({"status":"success","content":"public fixture ".repeat(1200)});
        journal(&app, &mut run, "first", "a.rs", &body).await;
        journal(&app, &mut run, "second", "a.rs", &body).await;
        let expected = dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        let list = run[FIELD].clone();
        assert!(list["origins"]["second"].is_object());
        let mut record = app
            .store
            .get(&record_key(&sid))
            .await
            .unwrap()
            .expect("the run's saves wrote the record");
        assert_eq!(record[FIELD], list);
        let next = |run: &Value| {
            let mut next = run.clone();
            next.as_object_mut().unwrap().remove(FIELD);
            next
        };
        let mut reader = next(&run);
        let (seen, changed) = app
            .engine()
            .dedup_compute_bounded(&mut reader, 8192, 1_000_000, &cancel)
            .await
            .unwrap();
        assert_eq!(seen, expected);
        assert_eq!(reader[FIELD], list);
        assert!(!changed);

        record[MARK]["digest"] = json!("another list");
        app.store.put(&record_key(&sid), &record).await.unwrap();
        let mut reader = next(&run);
        app.engine()
            .dedup_compute_bounded(&mut reader, 8192, 1_000_000, &cancel)
            .await
            .unwrap();
        // Built anew, and newer than the lost one, so it can be saved.
        assert!(reader[FIELD]["revision"].as_u64() > list["revision"].as_u64());
    }

    #[tokio::test]
    async fn duplicate_projection_preserves_journal_prefix_restart_and_compaction_primary() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let rid = crate::runtime_tests::queued(&app, &sid).await;
        let mut run = app.run(&rid).await.unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        let body = json!({"status":"success","content":"public fixture ".repeat(1200)});
        journal(&app, &mut run, "first", "a.rs", &body).await;
        let first = dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        assert_eq!(first.last().unwrap()["output"], body.to_string());
        journal(&app, &mut run, "second", "a.rs", &body).await;
        let second = dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        assert_eq!(&second[..first.len()], first.as_slice());
        let placeholder: Value =
            serde_json::from_str(second.last().unwrap()["output"].as_str().unwrap()).unwrap();
        assert_eq!(placeholder["reference_call_id"], "first");
        assert_eq!(
            app.store
                .tool_result(&sid, &rid, "second")
                .await
                .unwrap()
                .unwrap()["output"],
            body.to_string()
        );
        let mut restarted = app.run(&rid).await.unwrap();
        assert_eq!(
            dedup_prepare(&app, &mut restarted, 8192, &cancel)
                .await
                .unwrap(),
            second
        );
        restarted["input"]
            .as_array_mut()
            .unwrap()
            .retain(|item| item["call_id"] != "first");
        restarted["tool_result_projection"]["rebase"] = json!(true);
        app.save(&mut restarted).await.unwrap();
        let compacted = dedup_prepare(&app, &mut restarted, 8192, &cancel)
            .await
            .unwrap();
        assert_eq!(compacted.last().unwrap()["output"], body.to_string());
        assert_eq!(
            app.store
                .tool_result_origin(&sid, "first")
                .await
                .unwrap()
                .unwrap()
                .1["output"],
            body.to_string()
        );
        journal(&app, &mut restarted, "third", "a.rs", &body).await;
        let third = dedup_prepare(&app, &mut restarted, 8192, &cancel)
            .await
            .unwrap();
        let placeholder: Value =
            serde_json::from_str(third.last().unwrap()["output"].as_str().unwrap()).unwrap();
        assert_eq!(placeholder["reference_call_id"], "second");
        let before = third.clone();
        journal(
            &app,
            &mut restarted,
            "other",
            "b.rs",
            &json!({"status":"success","content":"other"}),
        )
        .await;
        let other = dedup_prepare(&app, &mut restarted, 8192, &cancel)
            .await
            .unwrap();
        assert_eq!(&other[..before.len()], before.as_slice());
    }

    #[tokio::test]
    async fn migration_preview_stays_stable_and_new_duplicates_reference_only_a_full_body() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let rid = crate::runtime_tests::queued(&app, &sid).await;
        let mut run = app.run(&rid).await.unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        let body = json!({"status":"success","content":"public original content ".repeat(1000)});
        journal(&app, &mut run, "seeded-preview", "a.rs", &body).await;
        let seeded = dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        assert_ne!(seeded.last().unwrap()["output"], body.to_string());
        journal(&app, &mut run, "first-full", "a.rs", &body).await;
        let full = dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        assert_eq!(&full[..seeded.len()], seeded.as_slice());
        assert_eq!(full.last().unwrap()["output"], body.to_string());
        journal(&app, &mut run, "later-placeholder", "a.rs", &body).await;
        let duplicate = dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        let receipt: Value =
            serde_json::from_str(duplicate.last().unwrap()["output"].as_str().unwrap()).unwrap();
        assert_eq!(receipt["reference_call_id"], "first-full");
        let reference = duplicate
            .iter()
            .find(|item| item["type"] == "function_call_output" && item["call_id"] == "first-full")
            .unwrap();
        assert_eq!(reference["output"], body.to_string());
    }

    #[tokio::test]
    async fn projection_pause_retains_input_and_only_marks_component_unavailability_for_restore() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let rid = crate::runtime_tests::queued(&app, &sid).await;
        let mut run = app.run(&rid).await.unwrap();
        let input = run["input"].clone();
        pause_dedup(
            &app,
            &mut run,
            &anyhow::anyhow!("prompts.json: placeholder is required"),
        )
        .await
        .unwrap();
        assert_eq!(run["status"], "paused");
        assert_eq!(run["input"], input);
        assert!(run["error"].as_str().unwrap().contains("prompts.json"));
        assert!(!crate::engine_components::retained_pause(&run));
        let mut controls = crate::engine_components::controls(&app.store.root).unwrap();
        controls.disabled.push("context-assembly".into());
        crate::engine_components::save_controls(&app.store.root, &controls).unwrap();
        pause_dedup(
            &app,
            &mut run,
            &anyhow::anyhow!("component withdrawn during projection"),
        )
        .await
        .unwrap();
        assert_eq!(run["input"], input);
        assert!(crate::engine_components::retained_pause(&run));
        assert_eq!(run["component_pause"]["component"], "context-assembly");
    }

    /// #782: an oversized request ended as a component pause, was resumed and failed again,
    /// without end. It ends the run, also while the component is unavailable.
    #[tokio::test]
    async fn an_oversized_request_ends_the_run_instead_of_pausing_it() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let rid = crate::runtime_tests::queued(&app, &sid).await;
        let mut run = app.run(&rid).await.unwrap();
        let mut controls = crate::engine_components::controls(&app.store.root).unwrap();
        controls.disabled.push("context-assembly".into());
        crate::engine_components::save_controls(&app.store.root, &controls).unwrap();
        pause_dedup(&app, &mut run, &anyhow::anyhow!("Engine request limit"))
            .await
            .unwrap();
        let stored = app.run(&rid).await.unwrap();
        assert_eq!(stored["status"], "failed");
        assert!(!crate::engine_components::retained_pause(&stored));
        assert!(stored["error"].as_str().unwrap().contains("more data"));
    }

    #[tokio::test]
    async fn parallel_result_completion_uses_recorded_call_order() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let rid = crate::runtime_tests::queued(&app, &sid).await;
        let mut run = app.run(&rid).await.unwrap();
        let cancel = tokio_util::sync::CancellationToken::new();
        dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        let body = json!({"status":"success","content":"same public output ".repeat(500)});
        journal(&app, &mut run, "first-parallel", "a.rs", &body).await;
        journal(&app, &mut run, "second-parallel", "a.rs", &body).await;
        let all = run["input"].as_array().unwrap().clone();
        let mut input: Vec<Value> = all
            .iter()
            .filter(|item| item["type"] != "function_call_output")
            .cloned()
            .collect();
        input.extend(
            all.iter()
                .rev()
                .filter(|item| item["type"] == "function_call_output")
                .cloned(),
        );
        run["input"] = json!(input);
        app.save(&mut run).await.unwrap();
        let projected = dedup_prepare(&app, &mut run, 8192, &cancel).await.unwrap();
        let second = projected
            .iter()
            .find(|item| {
                item["type"] == "function_call_output" && item["call_id"] == "second-parallel"
            })
            .unwrap();
        let receipt: Value = serde_json::from_str(second["output"].as_str().unwrap()).unwrap();
        assert_eq!(receipt["reference_call_id"], "first-parallel");
        let first = projected
            .iter()
            .find(|item| {
                item["type"] == "function_call_output" && item["call_id"] == "first-parallel"
            })
            .unwrap();
        assert_eq!(first["output"], body.to_string());
    }
}

#[cfg(test)]
mod repeated_call_id_tests {
    use super::*;

    /// Long chat fault (12-02): a model that reuses a tool call id in a chat pauses it as
    /// before. `pause_dedup` records the named id after it writes the run's error, so the pair
    /// matches; the id then reaches only the notice's operator detail. The run as chat readers
    /// and the diagnostics route project it, the session row (its notification) and the notice
    /// without its detail (what everyone but operators and administrators reads) carry none.
    #[tokio::test]
    async fn a_repeated_call_id_reaches_only_the_operator_detail() {
        let (_root, app) = crate::runtime_tests::fixture().await;
        let sid = crate::runtime_tests::conversation(&app).await;
        let rid = crate::runtime_tests::queued(&app, &sid).await;
        let mut run = app.run(&rid).await.unwrap();
        let id = "call_repeated_7";
        let call = json!({"type":"function_call","call_id":id,"name":"get_time","arguments":"{}"});
        let output = json!({"type":"function_call_output","call_id":id,"output":"12:00"});
        run["input"]
            .as_array_mut()
            .unwrap()
            .extend([call.clone(), output.clone(), call, output]);
        let cancel = tokio_util::sync::CancellationToken::new();
        let error = dedup_prepare(&app, &mut run, 8192, &cancel)
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "Ambiguous tool-result call identity");
        pause_dedup(&app, &mut run, &error).await.unwrap();
        let stored = app.run(&rid).await.unwrap();
        let error_text = "Tool result context paused: Ambiguous tool-result call identity";
        assert_eq!(stored["status"], "paused");
        assert_eq!(stored["error"], error_text);
        assert_eq!(stored["error_detail"]["error"], error_text);
        assert!(stored["error_detail"]["detail"]
            .as_str()
            .unwrap()
            .contains(id));
        assert!(!crate::public_run(&stored).to_string().contains(id));
        assert!(!crate::run_diagnostics(&stored).to_string().contains(id));
        let session = app
            .store
            .get(&format!("session:{sid}"))
            .await
            .unwrap()
            .unwrap();
        // The session note is the public text; the raw error stays with the run.
        assert_eq!(
            session["notification"],
            webagent_engine::runtime::failure::NEEDS_ADMIN
        );
        assert!(!session.to_string().contains(id));
        let (messages, _) = app.store.chat_snapshot(&sid).await.unwrap();
        let notice = messages
            .iter()
            .find(|item| item["role"] == "notice" && item["run_id"] == rid.as_str())
            .unwrap();
        assert!(notice["content"]["detail"].as_str().unwrap().contains(id));
        assert!(!notice["content"]["error"].to_string().contains(id));
        let mut reader = notice.clone();
        reader["content"].as_object_mut().unwrap().remove("detail");
        assert!(!reader.to_string().contains(id));
    }
}
