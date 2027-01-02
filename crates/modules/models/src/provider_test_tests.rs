use super::*;
use axum::{http::StatusCode, response::IntoResponse, routing::get, Json, Router};

fn file(id: &str, base_url: &str) -> File {
    serde_json::from_value(json!({"provider":id,"name":"New","base_url":base_url,
        "api_style":"openai"}))
    .unwrap()
}

fn failure(kind: FailureKind, http_status: Option<u16>) -> ProviderFailure {
    let error = crate::transport::typed_failure(kind, false, "x");
    let mut failure = error.downcast::<ProviderFailure>().unwrap();
    failure.http_status = http_status;
    failure
}

struct Rows;
impl crate::discovery::ModelDiscovery for Rows {
    async fn provider_models(
        &self,
        _: &str,
        rows: &[Value],
        _: &Value,
        _: &Value,
    ) -> Result<Vec<Value>> {
        Ok(rows.to_vec())
    }
    async fn subscription_models(&self, _: &Value) -> Result<Value> {
        unreachable!()
    }
}

struct Linked;
impl Projection for Linked {
    async fn project<'a>(
        &'a self,
        input: &'a webagent_provider_contracts::RequestV1,
        _: &'a CancellationToken,
    ) -> Result<webagent_provider_contracts::ResultV1> {
        webagent_provider_projection::project(input)
    }
}

/// How the fake provider answers a call: normally, without ever using a tool, or with a status.
#[derive(Clone, Copy)]
enum Fake {
    Works,
    NoTools,
    Status(u16),
}

async fn answer(fake: Fake, body: Value) -> impl IntoResponse {
    let sse = |delta: Value, end: &str| {
        let event = json!({"choices":[{"delta":delta,"finish_reason":end}]});
        let body = format!("data: {event}\n\ndata: [DONE]\n\n");
        ([("content-type", "text/event-stream")], body).into_response()
    };
    match fake {
        Fake::Status(status) => StatusCode::from_u16(status).unwrap().into_response(),
        Fake::Works if body["tools"].is_array() => sse(
            json!({"tool_calls":[{"index":0,"id":"c","function":{"name":TOOL,"arguments":"{\"word\":\"OK\"}"}}]}),
            "tool_calls",
        ),
        _ => sse(json!({"content":"OK"}), "stop"),
    }
}

async fn test_against(fake: Fake, listing: StatusCode, model: &str) -> Outcome {
    let file = crate::providers::file(ProviderId::OPENROUTER)
        .unwrap()
        .unwrap();
    let tokens = crate::provider::keyed(file.provider, "fixture-key").unwrap();
    test_of(&file, &tokens, fake, listing, model).await
}

async fn test_of(
    file: &File,
    tokens: &Value,
    fake: Fake,
    listing: StatusCode,
    model: &str,
) -> Outcome {
    let rows = json!({"data":[{"id":"vendor/model"}]});
    let list = move || async move { (listing, Json(rows)) };
    let reply = move |Json(body): Json<Value>| answer(fake, body);
    let app = Router::new().route("/", get(list).post(reply));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let client = crate::transport::Provider::for_test(format!("http://{address}/"));
    let outcome = run(&client, &Linked, file, tokens, model, &Rows).await;
    server.abort();
    outcome
}

fn results(outcome: &Outcome) -> Vec<&'static str> {
    outcome.steps.iter().map(|step| step.result).collect()
}

#[tokio::test]
async fn a_working_provider_passes_with_or_without_a_model_list() {
    let all = test_against(Fake::Works, StatusCode::OK, "vendor/model").await;
    assert!(all.passed && all.cause.is_none());
    assert_eq!(results(&all), ["passed", "passed", "passed"]);
    let no_list = test_against(Fake::Works, StatusCode::NOT_IMPLEMENTED, "typed-model").await;
    assert!(no_list.passed && no_list.cause.is_none());
    assert_eq!(results(&no_list), ["skipped", "passed", "passed"]);
}

#[tokio::test]
async fn a_persons_own_provider_is_tested_and_its_models_stay_theirs() {
    let own = crate::custom::Custom {
        base_url: "https://llm.example.com/v1".into(),
        api_style: ApiStyle::Openai,
    };
    let (file, tokens) = (own.file(), own.keyed("fixture-key"));
    let works = test_of(&file, &tokens, Fake::Works, StatusCode::OK, "vendor/model").await;
    assert!(works.passed, "{:?}", works.steps);
    assert!(crate::facts::reported(ProviderId::CUSTOM).is_empty());
}

#[tokio::test]
async fn a_failed_test_says_whose_fault_it_is() {
    // A refused key ends the test at the listing.
    let key = test_against(Fake::Works, StatusCode::UNAUTHORIZED, "vendor/model").await;
    assert_eq!((key.passed, key.cause), (false, Some(Cause::Key)));
    assert_eq!(results(&key), ["failed"]);
    // A key that may not read the list can still answer.
    let no_list = test_against(Fake::Works, StatusCode::FORBIDDEN, "vendor/model").await;
    assert!(no_list.passed);
    let address = test_against(Fake::Status(404), StatusCode::BAD_REQUEST, "vendor/model").await;
    assert_eq!(address.cause, Some(Cause::Address));
    assert_eq!(address.failure().unwrap().name, "Reply");
    // With a list from the same address, a listed model that takes no chat calls or a mistyped name.
    let kind = test_against(Fake::Status(404), StatusCode::OK, "vendor/model").await;
    assert_eq!((kind.passed, kind.cause), (false, None));
    let outage = test_against(Fake::Status(503), StatusCode::SERVICE_UNAVAILABLE, "m").await;
    assert_eq!((outage.passed, outage.cause), (false, None));
    let typed = test_against(Fake::Status(404), StatusCode::OK, "vendor/typo").await;
    assert_eq!((typed.passed, typed.cause), (false, None));
    // A model that answers in words instead of using the tool says nothing about the provider.
    let words = test_against(Fake::NoTools, StatusCode::OK, "vendor/model").await;
    assert_eq!((words.passed, words.cause), (false, None));
    assert_eq!(results(&words), ["passed", "passed", "failed"]);
}

#[test]
fn only_what_the_provider_or_its_file_causes_has_a_cause() {
    use FailureKind::*;
    let missing = Listing::Missing;
    for (kind, status) in [
        (QuotaExhausted, Some(402)),
        (Transient, Some(429)),
        (Transient, Some(503)),
        (Cancelled, None),
        (ContextLimit, Some(400)),
        (ModelUnavailable, Some(404)),
    ] {
        for tool in [false, true] {
            assert_eq!(Cause::of(&failure(kind, status), tool, missing), None);
        }
    }
    let refused = failure(MalformedRequest, Some(400));
    assert_eq!(Cause::of(&refused, false, missing), Some(Cause::Request));
    assert_eq!(
        Cause::of(&refused, true, Listing::Offered),
        Some(Cause::Tools)
    );
    assert_eq!(Cause::of(&refused, false, Listing::Other), None);
    let garbled = failure(Protocol, None);
    assert_eq!(Cause::of(&garbled, false, missing), Some(Cause::Format));
    let silent = failure(Transient, None);
    assert_eq!(Cause::of(&silent, false, missing), None);
    assert_eq!(
        Cause::of(&silent, false, Listing::Unreachable),
        Some(Cause::Unreachable)
    );
    // The transport's own words for a reply that ran into the test's token limit.
    let long =
        crate::transport::typed_failure(Protocol, true, "Provider response reached token limit");
    assert_eq!(cause(&long, false, Listing::Offered), None);
    // So do a model that declines and an answer that ended for an unknown reason.
    let ended = format!("{}: it stopped with other", crate::transport::ANSWER_ENDED);
    for (kind, detail) in [
        (PolicyRejected, crate::transport::ANSWER_REFUSED),
        (Protocol, ended.as_str()),
    ] {
        let early = crate::transport::typed_failure(kind, true, detail);
        assert_eq!(cause(&early, false, Listing::Offered), None, "{detail}");
    }
}

fn failed(cause: Cause) -> Outcome {
    Outcome {
        cause: Some(cause),
        ..Outcome::default()
    }
}

#[test]
fn a_pass_lifts_the_mark_for_everyone_until_the_address_changes() {
    let state = tempfile::tempdir().unwrap();
    let state = state.path();
    let new = file("added_later", "https://api.example.com/v1");
    let passed = Outcome {
        passed: true,
        ..Outcome::default()
    };
    assert!(untested_in(state, &new));
    assert_eq!(
        note_in(state, &new, "alice", "m", &passed, 7).unwrap(),
        None
    );
    assert!(!untested_in(state, &new));
    // Later failures never bring the mark back; two people make one worth reporting.
    let later = |person| note_in(state, &new, person, "m", &failed(Cause::Format), 8).unwrap();
    assert_eq!(later("bob"), None);
    assert_eq!(later("dan").unwrap().people, 2);
    assert!(!untested_in(state, &new));
    assert!(untested_in(
        state,
        &file("added_later", "https://other.example.com/v1")
    ));
    let mut style = new.clone();
    style.api_style = Some(ApiStyle::Anthropic);
    assert!(untested_in(state, &style));
    let saved = std::fs::read_to_string(path(state, new.provider)).unwrap();
    assert!(!saved.contains("alice") && !saved.contains("bob"));
}

#[test]
fn providers_tested_before_start_tested_at_their_own_address_only() {
    let state = tempfile::tempdir().unwrap();
    let state = state.path();
    assert!(!untested_in(
        state,
        &file("deepseek", "https://api.deepseek.com")
    ));
    assert!(untested_in(
        state,
        &file("deepseek", "https://api.example.com")
    ));
    assert!(untested_in(
        state,
        &file("groq", "https://api.groq.com/openai/v1")
    ));
}

#[test]
fn a_problem_is_reported_once_per_person_and_refused_keys_only_for_two() {
    let state = tempfile::tempdir().unwrap();
    let state = state.path();
    let mut new = file("added_later", "https://api.example.com/v1");
    let note = |file: &File, person: &str, cause: Cause| {
        note_in(state, file, person, "m", &failed(cause), 1)
            .unwrap()
            .map(|problem| problem.people)
    };
    assert_eq!(note(&new, "alice", Cause::Address), Some(1));
    assert_eq!(note(&new, "alice", Cause::Address), None);
    assert_eq!(note(&new, "bob", Cause::Address), Some(2));
    assert_eq!(note(&new, "alice", Cause::Key), None);
    assert_eq!(note(&new, "alice", Cause::Key), None);
    assert_eq!(note(&new, "bob", Cause::Key), Some(2));
    // An edited file is a new attempt.
    new.max_completion_tokens = true;
    assert_eq!(note(&new, "alice", Cause::Address), Some(1));
    // Once a test passed, a refused key is the tester's own.
    let passed = Outcome {
        passed: true,
        ..Outcome::default()
    };
    note_in(state, &new, "carol", "m", &passed, 2).unwrap();
    assert_eq!(note(&new, "alice", Cause::Key), None);
    assert_eq!(note(&new, "bob", Cause::Key), None);
    assert_eq!(note(&new, "bob", Cause::Address), None);
    assert_eq!(note(&new, "alice", Cause::Address), Some(2));
}

#[test]
fn an_alert_goes_out_once_a_day_and_a_lost_report_is_made_again() {
    let state = tempfile::tempdir().unwrap();
    let state = state.path();
    let new = file("added_later", "https://api.example.com/v1");
    let fails = |person: &str, now: u64| {
        note_in(state, &new, person, "m", &failed(Cause::Address), now)
            .unwrap()
            .unwrap()
    };
    let first = fails("alice", 1);
    assert!(first.alert);
    unreported_in(state, &new, "alice", first).unwrap();
    assert_eq!(fails("alice", 2), first);
    let passed = Outcome {
        passed: true,
        ..Outcome::default()
    };
    note_in(state, &new, "alice", "m", &passed, 3).unwrap();
    let fault = failed(Cause::Address);
    note_in(state, &new, "alice", "m", &fault, 4).unwrap();
    assert!(!fails("bob", 5).alert);
    note_in(state, &new, "alice", "m", &passed, 6).unwrap();
    note_in(state, &new, "alice", "m", &fault, 7).unwrap();
    assert!(fails("bob", 2 + ALERT_PAUSE).alert);
}
