//! Every way a call can end, against local servers that answer like each provider.
use super::*;
use crate::decision::Decide;
use crate::provider::{CallDraft, ProviderId, ProviderSelection};
use crate::transport::{BridgeCall, BridgeQueue, Provider};
use axum::body::{Body, Bytes};
use serde_json::json;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

/// 40 bytes of text: 10 tokens when nothing better is known.
const TEXT: &str = "0123456789012345678901234567890123456789";

/// A key of the Model catalog, as the credential functions hand it out.
fn catalog_key(kind: &str) -> Value {
    json!({"api_key":"fixture","access_token":"fixture","catalog_call":{"owner":"u_owner",
        "agent":"agent-1","requester":"u_guest","entry_id":"cloud","model":"cloud-model",
        "kind":kind,"billable":false}})
}

/// A server that sends `answer` to every request, then ends it or (`hold`) leaves it open; and
/// how many requests it got.
async fn server(answer: Vec<u8>, hold: bool) -> (Provider, Arc<AtomicUsize>) {
    let asked = Arc::new(AtomicUsize::new(0));
    let (answer, counted) = (Bytes::from(answer), asked.clone());
    let app = axum::Router::new().fallback(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        let first =
            futures_util::stream::once(std::future::ready(Ok::<_, std::io::Error>(answer.clone())));
        async move {
            if hold {
                use futures_util::StreamExt;
                Body::from_stream(first.chain(futures_util::stream::pending()))
            } else {
                Body::from_stream(first)
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (
        Provider::for_test(format!("http://{address}/responses")),
        asked,
    )
}

fn stream(events: &[Value]) -> Vec<u8> {
    events
        .iter()
        .map(|event| format!("data: {event}\n\n"))
        .collect::<String>()
        .into_bytes()
}

/// What the caller does shortly after the first text arrived.
#[derive(Clone, Copy, PartialEq)]
enum Then {
    /// Wait for the end; a Stop that comes after it changes nothing.
    Wait,
    /// Stop, as a person does.
    Stop,
    /// Drop the call, as a time limit does.
    Drop,
}

async fn call(provider: &Provider, id: ProviderId, tokens: &Value, then: Then) -> Option<Row> {
    let selection = ProviderSelection {
        provider: id,
        model: "fixture".into(),
    };
    let cancel = CancellationToken::new();
    let ready = CallDraft::new(
        &selection,
        vec![json!({"role":"user","content":"q".repeat(400)})],
        vec![],
        "session",
        "help",
    )
    .validate()
    .unwrap()
    .bind_credentials(tokens, &cancel)
    .unwrap();
    let receipt = ready.receipt();
    let (sender, mut text) = mpsc::channel::<String>(8);
    let given_up = Arc::new(Notify::new());
    let reader = tokio::spawn({
        let (cancel, given_up) = (cancel.clone(), given_up.clone());
        async move {
            let _ = text.recv().await;
            tokio::time::sleep(Duration::from_millis(150)).await;
            match then {
                Then::Wait => {}
                Then::Stop => cancel.cancel(),
                Then::Drop => given_up.notify_one(),
            }
            while text.recv().await.is_some() {}
        }
    });
    let mut dispatch = Box::pin(provider.dispatch(ready, sender, cancel));
    let ended = tokio::select! {
        result = &mut dispatch => Some(result),
        () = given_up.notified() => None,
    };
    drop(dispatch);
    reader.await.unwrap();
    assert_eq!(ended.is_none(), then == Then::Drop);
    if then != Then::Drop {
        receipt.stopped();
    }
    let recorder = provider.recorder().unwrap();
    assert!(
        recorder.rows().is_empty(),
        "the receipt keeps the record back"
    );
    drop(receipt);
    let mut rows = recorder.rows();
    assert!(rows.len() <= 1, "{rows:?}");
    rows.pop()
}

/// How a case ends: outcome, input (`None`: estimated from the request), cached, cache write,
/// output and whether it is an estimate.
type Expected = (Outcome, Option<u64>, u64, u64, u64, bool);

fn check(name: &str, row: Option<Row>, expected: Expected) {
    let row = row.unwrap_or_else(|| panic!("{name}: no record"));
    let (outcome, input, cached_input, cache_write, output, estimated) = expected;
    match input {
        Some(input) => assert_eq!(row.counts.input, input, "{name}: {row:?}"),
        // The question is 400 bytes; the request adds a few names.
        None => assert!((100..150).contains(&row.counts.input), "{name}: {row:?}"),
    }
    let found = (
        row.outcome,
        row.counts.cached_input,
        row.counts.cache_write,
        row.counts.output,
        row.counts.estimated,
    );
    assert_eq!(
        found,
        (outcome, cached_input, cache_write, output, estimated),
        "{name}: {row:?}"
    );
    assert_eq!(
        (row.owner.as_str(), row.agent.as_str()),
        ("u_owner", "agent-1")
    );
    assert_eq!(
        (row.requester.as_str(), row.entry_id.as_str()),
        ("u_guest", "cloud")
    );
    assert_eq!((row.model.as_str(), row.kind), ("cloud-model", "reply"));
    assert!(!row.billable);
}

use Outcome::{Completed, Failed, Stopped};

/// Anthropic reports 1,000 new and 100,000 cache-write tokens apart; every ending records the
/// whole input of 101,000.
#[tokio::test]
async fn anthropic_calls_are_recorded_however_they_end() {
    let start = json!({"type":"message_start","message":{"usage":{"input_tokens":1_000,
        "cache_creation_input_tokens":100_000,"cache_read_input_tokens":0,"output_tokens":1}}});
    let silent = json!({"type":"message_start","message":{}});
    let open = json!({"type":"content_block_start","index":0,"content_block":{"type":"text"}});
    let text = json!({"type":"content_block_delta","index":0,
        "delta":{"type":"text_delta","text":TEXT}});
    let thought = json!({"type":"content_block_delta","index":0,
        "delta":{"type":"thinking_delta","thinking":TEXT}});
    let end = |reason: &str| {
        json!({"type":"message_delta","delta":{"stop_reason":reason},
            "usage":{"output_tokens":500}})
    };
    let quiet_end = json!({"type":"message_delta","delta":{"stop_reason":"end_turn"}});
    let stop = json!({"type":"message_stop"});
    let error = json!({"type":"error","error":{"type":"overloaded_error"}});
    let begun = [start.clone(), open.clone(), text.clone()];
    let with = |more: &[Value]| [&begun[..], more].concat();
    let whole = with(&[end("end_turn"), stop.clone()]);
    let known =
        |outcome, output, estimated| (outcome, Some(101_000), 0, 100_000, output, estimated);
    let cases: Vec<(&str, Vec<Value>, bool, Then, Expected)> = vec![
        (
            "completed",
            whole,
            false,
            Then::Wait,
            known(Completed, 500, false),
        ),
        (
            "completed without usage",
            vec![silent, open, text.clone(), quiet_end, stop],
            false,
            Then::Wait,
            (Completed, None, 0, 0, 10, true),
        ),
        (
            "stopped halfway",
            begun.to_vec(),
            true,
            Then::Stop,
            known(Stopped, 10, true),
        ),
        (
            "stopped while thinking",
            with(&[thought]),
            true,
            Then::Stop,
            known(Stopped, 20, true),
        ),
        (
            "stopped just before the end",
            with(&[end("end_turn")]),
            true,
            Then::Stop,
            known(Stopped, 500, false),
        ),
        (
            "output limit",
            with(&[end("max_tokens")]),
            false,
            Then::Wait,
            known(Failed, 500, false),
        ),
        (
            "refusal",
            with(&[end("refusal")]),
            false,
            Then::Wait,
            known(Failed, 500, false),
        ),
        (
            "broken off",
            begun.to_vec(),
            false,
            Then::Wait,
            known(Failed, 10, true),
        ),
        (
            "error event",
            with(&[error]),
            false,
            Then::Wait,
            known(Failed, 10, true),
        ),
        (
            "time limit",
            begun.to_vec(),
            true,
            Then::Drop,
            known(Failed, 10, true),
        ),
    ];
    for (name, events, hold, then, expected) in cases {
        let (provider, _) = server(stream(&events), hold).await;
        let row = call(
            &provider,
            ProviderId::ANTHROPIC_API,
            &catalog_key("reply"),
            then,
        )
        .await;
        check(name, row, expected);
    }
}

#[tokio::test]
async fn subscription_calls_are_recorded_however_they_end() {
    let text = json!({"type":"response.output_text.delta","delta":TEXT});
    let hidden = [
        json!({"type":"response.function_call_arguments.delta","delta":TEXT}),
        json!({"type":"response.reasoning_summary_text.delta","delta":TEXT}),
        json!({"type":"response.image_generation_call.partial_image","partial_image_b64":TEXT}),
    ];
    let usage = json!({"input_tokens":1_000,"output_tokens":500,
        "input_tokens_details":{"cached_tokens":600}});
    let end = |kind: &str, status: &str, usage: &Value| json!({"type":kind,"response":{"status":status,"output":[],"usage":usage}});
    let known = |outcome| (outcome, Some(1_000), 600, 0, 500, false);
    let silent = |outcome| (outcome, Some(0), 0, 0, 10, true);
    let cases: Vec<(&str, Vec<Value>, bool, Then, Expected)> = vec![
        (
            "completed",
            vec![text.clone(), end("response.completed", "completed", &usage)],
            false,
            Then::Wait,
            known(Completed),
        ),
        (
            "completed without usage",
            vec![
                text.clone(),
                end("response.completed", "completed", &Value::Null),
            ],
            false,
            Then::Wait,
            (Completed, None, 0, 0, 10, true),
        ),
        (
            "stopped, with hidden text but never picture data",
            [&[text.clone()][..], &hidden].concat(),
            true,
            Then::Stop,
            (Stopped, None, 0, 0, 30, true),
        ),
        (
            "failed with usage",
            vec![text.clone(), end("response.failed", "failed", &usage)],
            false,
            Then::Wait,
            known(Failed),
        ),
        (
            "output limit",
            vec![
                text.clone(),
                end("response.incomplete", "incomplete", &usage),
            ],
            false,
            Then::Wait,
            known(Failed),
        ),
        (
            "error event",
            vec![text.clone(), json!({"type":"error"})],
            false,
            Then::Wait,
            silent(Failed),
        ),
        (
            "broken off",
            vec![text.clone()],
            false,
            Then::Wait,
            silent(Failed),
        ),
        ("time limit", vec![text], true, Then::Drop, silent(Failed)),
    ];
    for (name, events, hold, then, expected) in cases {
        let (provider, _) = server(stream(&events), hold).await;
        let id = ProviderId::OpenaiSubscription;
        let row = call(&provider, id, &catalog_key("reply"), then).await;
        check(name, row, expected);
    }
}

#[tokio::test]
async fn compatible_calls_are_recorded_however_they_end() {
    let text = json!({"choices":[{"delta":{"content":TEXT}}]});
    let hidden = [
        json!({"choices":[{"delta":{"reasoning_content":TEXT}}]}),
        json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"c","function":
            {"name":"read","arguments":TEXT}}]}}]}),
    ];
    let end = |reason: &str| json!({"choices":[{"delta":{},"finish_reason":reason}]});
    let usage = json!({"choices":[],"usage":{"prompt_tokens":1_000,"completion_tokens":500,
        "prompt_tokens_details":{"cached_tokens":600}}});
    let silent = |outcome| (outcome, Some(0), 0, 0, 10, true);
    let known = |outcome| (outcome, Some(1_000), 600, 0, 500, false);
    let cases: Vec<(&str, Vec<Value>, bool, Then, Expected)> = vec![
        (
            "completed",
            vec![text.clone(), end("stop"), usage.clone()],
            false,
            Then::Wait,
            known(Completed),
        ),
        (
            "completed without usage",
            vec![text.clone(), end("stop")],
            false,
            Then::Wait,
            (Completed, None, 0, 0, 10, true),
        ),
        (
            "stopped halfway",
            [&[text.clone()][..], &hidden].concat(),
            true,
            Then::Stop,
            (Stopped, None, 0, 0, 30, true),
        ),
        (
            "stopped just before the end",
            vec![text.clone(), end("stop"), usage],
            true,
            Then::Stop,
            known(Stopped),
        ),
        (
            "output limit",
            vec![text.clone(), end("length")],
            false,
            Then::Wait,
            silent(Failed),
        ),
        (
            "error event",
            vec![text.clone(), json!({"error":{"message":"x"}})],
            false,
            Then::Wait,
            silent(Failed),
        ),
        (
            "broken off",
            vec![text.clone()],
            false,
            Then::Wait,
            silent(Failed),
        ),
        ("time limit", vec![text], true, Then::Drop, silent(Failed)),
    ];
    for (name, events, hold, then, expected) in cases {
        let (provider, _) = server(stream(&events), hold).await;
        let row = call(&provider, ProviderId::DEEPSEEK, &catalog_key("reply"), then).await;
        check(name, row, expected);
    }
}

/// A bridge that sends one piece of text at once and then `answer`; without one it waits for the
/// Stop, as the app's queue does.
struct Bridge(Option<std::result::Result<Value, FailureKind>>);
impl BridgeQueue for Bridge {
    fn exchange(
        &self,
        call: BridgeCall,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value>> + Send + '_>> {
        Box::pin(async move {
            if let Some(late) = &call.late {
                let _ = late.send("late text".into()).await;
            }
            match &self.0 {
                Some(Ok(answer)) => Ok(answer.clone()),
                Some(Err(kind)) => Err(typed_failure(*kind, true, "fixture")),
                None => {
                    call.cancel.cancelled().await;
                    Err(typed_failure(FailureKind::Cancelled, true, "fixture"))
                }
            }
        })
    }
}

#[tokio::test]
async fn bridge_calls_are_recorded_however_they_end() {
    let message = json!({"role":"assistant","content":TEXT});
    let usage = json!({"prompt_tokens":1_000,"completion_tokens":500,"cost_usd":0.25,
        "prompt_tokens_details":{"cached_tokens":600,"cache_write_tokens":300}});
    let nothing = |outcome| (outcome, Some(0), 0, 0, 0, false);
    let cases: Vec<(&str, Bridge, Then, Expected)> = vec![
        (
            "completed",
            Bridge(Some(Ok(json!({"message":message,"usage":usage})))),
            Then::Wait,
            (Completed, Some(1_000), 600, 300, 500, false),
        ),
        (
            "completed without usage",
            Bridge(Some(Ok(json!({"message":message})))),
            Then::Wait,
            (Completed, None, 0, 0, 10, true),
        ),
        // The late text of a stopped call goes past the meter.
        ("stopped", Bridge(None), Then::Stop, nothing(Stopped)),
        ("time limit", Bridge(None), Then::Drop, nothing(Failed)),
        (
            "failed",
            Bridge(Some(Err(FailureKind::Transient))),
            Then::Wait,
            nothing(Failed),
        ),
    ];
    for (name, bridge, then, expected) in cases {
        let provider = Provider::new()
            .with_bridge(Arc::new(bridge))
            .with_recorder(Recorder::in_memory());
        let row = call(
            &provider,
            ProviderId::ClaudeBridge,
            &catalog_key("reply"),
            then,
        )
        .await;
        let cost = row.as_ref().and_then(|row| row.counts.cost_micros);
        check(name, row, expected);
        assert_eq!(cost, (name == "completed").then_some(250_000));
    }
}

/// Owners' own and Local models carry no facts: no record, also when nothing could record it.
#[tokio::test]
async fn own_models_leave_no_record() {
    let events = stream(&[json!({"choices":[{"delta":{"content":"ok"},"finish_reason":"stop"}]})]);
    let (mut provider, asked) = server(events, false).await;
    let own = json!({"api_key":"fixture"});
    assert!(call(&provider, ProviderId::DEEPSEEK, &own, Then::Wait)
        .await
        .is_none());
    provider.recorder = None;
    let selection = ProviderSelection {
        provider: ProviderId::DEEPSEEK,
        model: "fixture".into(),
    };
    let send = |tokens: Value| {
        let (provider, selection) = (provider.clone(), selection.clone());
        async move {
            let cancel = CancellationToken::new();
            let ready = CallDraft::new(&selection, vec![], vec![], "s", "help")
                .validate()?
                .bind_credentials(&tokens, &cancel)?;
            provider
                .dispatch(ready, mpsc::channel(8).0, cancel)
                .await
                .map(|_| ())
        }
    };
    // The reader is gone, so only "a request was sent" is asked here.
    let _ = send(own).await;
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    // A catalog call that nobody records, or that nobody would pay for, is never sent.
    let error = send(catalog_key("reply")).await.unwrap_err();
    assert!(
        error.to_string().contains("cannot be recorded"),
        "{error:#}"
    );
    for missing in ["owner", "agent"] {
        let mut key = catalog_key("reply");
        key["catalog_call"][missing] = json!("");
        let error = send(key).await.unwrap_err();
        assert!(error.to_string().contains("who pays"), "{error:#}");
    }
    assert_eq!(asked.load(Ordering::SeqCst), 2);
}

/// Stopped before the request went out: nothing was sent, so there is no record.
#[tokio::test]
async fn a_call_stopped_before_it_was_sent_leaves_no_record() {
    let (provider, asked) = server(Vec::new(), false).await;
    let selection = ProviderSelection {
        provider: ProviderId::DEEPSEEK,
        model: "fixture".into(),
    };
    let cancel = CancellationToken::new();
    let tokens = catalog_key("reply");
    let ready = CallDraft::new(&selection, vec![], vec![], "s", "help")
        .validate()
        .unwrap()
        .bind_credentials(&tokens, &cancel)
        .unwrap();
    cancel.cancel();
    let sent = provider.dispatch(ready, mpsc::channel(8).0, cancel).await;
    assert!(sent.is_err());
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    assert!(provider.recorder().unwrap().rows().is_empty());
}

fn rows(provider: &Provider) -> Vec<Row> {
    provider.recorder().unwrap().rows()
}

#[tokio::test]
async fn decisions_are_recorded_with_the_callers_check() {
    let body = json!({"model":"jev","state":"s".repeat(400),"questions":{}});
    let answer = json!({"answers":{},"usage":{"input_tokens":20,"output_tokens":5}});
    let tokens = catalog_key("decision");
    let ask = || Decide {
        provider: ProviderId::Typesafe,
        tokens: &tokens,
        body: &body,
        limit: Duration::from_secs(5),
        https_only: true,
    };
    let (provider, _) = server(answer.to_string().into_bytes(), false).await;
    assert_eq!(provider.decide(ask(), Ok).await.unwrap(), answer);
    let refused = provider
        .decide(ask(), |_| -> Result<()> { anyhow::bail!("not an option") })
        .await;
    assert!(refused.is_err());
    let found: Vec<_> = rows(&provider)
        .iter()
        .map(|row| (row.kind, row.outcome, row.counts.input, row.counts.output))
        .collect();
    assert_eq!(
        found,
        [("decision", Completed, 20, 5), ("decision", Failed, 20, 5)]
    );
    // Broken JSON: nothing was reported.
    let (provider, _) = server(b"no".to_vec(), false).await;
    assert!(provider.decide(ask(), Ok).await.is_err());
    let row = rows(&provider).remove(0);
    assert_eq!((row.outcome, row.counts), (Failed, Default::default()));
    // Given up by the caller's time limit, which nobody pays for.
    let (provider, _) = server(b"{".to_vec(), true).await;
    let given_up =
        tokio::time::timeout(Duration::from_millis(200), provider.decide(ask(), Ok)).await;
    assert!(given_up.is_err());
    assert_eq!(rows(&provider)[0].outcome, Failed);
}

#[tokio::test]
async fn pictures_are_recorded_and_never_estimated_from_their_data() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let picture = STANDARD.encode([&b"\x89PNG\r\n\x1a\n"[..], &[7; 4_000]].concat());
    let plain = |usage: Value| json!({"data":[{"b64_json":picture}],"usage":usage});
    let subscription = json!({"type":"response.completed","response":{"status":"completed",
        "output":[{"type":"image_generation_call","result":picture}]}});
    let partial = json!({"type":"response.image_generation_call.partial_image",
        "partial_image_b64":picture});
    let cases = [
        (
            ProviderId::OPENAI_API,
            plain(json!({"input_tokens":12,"output_tokens":1_290}))
                .to_string()
                .into_bytes(),
            (Completed, 12, 1_290, false),
        ),
        (
            ProviderId::OPENAI_API,
            plain(Value::Null).to_string().into_bytes(),
            (Completed, 100, 0, true),
        ),
        (
            ProviderId::GEMINI,
            json!({"candidates":[{"content":{"parts":[{"inlineData":{"data":picture}}]}}],
                "usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":1_290}})
            .to_string()
            .into_bytes(),
            (Completed, 12, 1_290, false),
        ),
        (
            ProviderId::OpenaiSubscription,
            stream(&[partial, subscription]),
            (Completed, 100, 0, true),
        ),
        (
            ProviderId::OPENAI_API,
            json!({"data":[],"usage":{"input_tokens":12,"output_tokens":0}})
                .to_string()
                .into_bytes(),
            (Failed, 12, 0, false),
        ),
    ];
    for (id, answer, expected) in cases {
        let (provider, _) = server(answer, false).await;
        let selection = ProviderSelection {
            provider: id,
            model: "painter".into(),
        };
        let made = provider
            .generate_image(
                &selection,
                &catalog_key("image"),
                &"q".repeat(400),
                false,
                "session",
                CancellationToken::new(),
            )
            .await;
        assert_eq!(made.is_ok(), expected.0 == Completed, "{id:?}");
        let rows = rows(&provider);
        assert_eq!(rows.len(), 1, "{id:?}");
        let row = &rows[0];
        let found = (
            row.outcome,
            row.counts.input,
            row.counts.output,
            row.counts.estimated,
        );
        assert_eq!((row.kind, found), ("image", expected), "{id:?}");
    }
}

#[test]
fn request_text_is_counted_without_pictures() {
    let image = format!("data:image/png;base64,{}", "A".repeat(100_000));
    for part in [
        json!({"type":"image_url","image_url":{"url":image}}),
        json!({"type":"image","source":{"type":"base64","data":"A".repeat(100_000)}}),
        json!({"type":"image_generation_call","result":"A".repeat(100_000)}),
    ] {
        let size = text_bytes(&json!({"content":[{"text":"q".repeat(400)}, part]}));
        assert!((6_400..6_450).contains(&size), "{size}");
    }
}

/// Measuring a stream of 10,000 pieces costs well under 50 microseconds a piece.
#[tokio::test]
async fn measuring_a_long_stream_is_cheap() {
    let mut events = vec![
        json!({"type":"message_start","message":{"usage":{"input_tokens":1_000}}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text"}}),
    ];
    let piece = json!({"type":"content_block_delta","index":0,
        "delta":{"type":"text_delta","text":"word"}});
    events.extend(std::iter::repeat_n(piece, 10_000));
    events.extend([
        json!({"type":"message_delta","delta":{"stop_reason":"end_turn"},
            "usage":{"output_tokens":10_000}}),
        json!({"type":"message_stop"}),
    ]);
    let answer = stream(&events);
    let mut fastest = [Duration::MAX; 2];
    for _ in 0..3 {
        for (index, tokens) in [json!({"api_key":"fixture"}), catalog_key("reply")]
            .iter()
            .enumerate()
        {
            let (provider, _) = server(answer.clone(), false).await;
            let started = Instant::now();
            let row = call(&provider, ProviderId::ANTHROPIC_API, tokens, Then::Wait).await;
            fastest[index] = fastest[index].min(started.elapsed());
            assert_eq!(
                row.map(|row| row.counts.output),
                [None, Some(10_000)][index]
            );
        }
    }
    let [plain, measured] = fastest;
    eprintln!("10,000 pieces: {plain:?} without a record, {measured:?} with one");
    assert!(
        measured.saturating_sub(plain) < Duration::from_millis(500),
        "{plain:?} {measured:?}"
    );
}
