//! The provider Test button's route: runs the test and tells administrators what it showed.
use super::*;
use webagent_issue_reporting::{Detected, Issues, Open};
use webagent_models::api::provider_test::{test, Input, Tested};

pub(super) async fn provider_test(
    State(app): State<App>,
    Extension(identity): Extension<Value>,
    Json(input): Json<Input>,
) -> Api {
    let runtime = app.models_runtime();
    let tested = test(
        &runtime,
        identity,
        input,
        &crate::model_discovery::Service,
        &Engine(&app.store.root),
    )
    .await
    .map_err(ApiError::from)?;
    // A failed report never hides the result from the tester.
    let told = tell_administrators(&app, &tested).await;
    if let Err(error) = &told {
        tracing::warn!(%error, "Provider test result not reported");
        tested.unreported()?;
    }
    Ok(Json(tested.view(told.unwrap_or(false))))
}

/// The registered request translation, as every model call uses it.
struct Engine<'a>(&'a std::path::Path);
impl webagent_models::transport::Projection for Engine<'_> {
    async fn project<'a>(
        &'a self,
        input: &'a webagent_provider_contracts::RequestV1,
        cancel: &'a tokio_util::sync::CancellationToken,
    ) -> anyhow::Result<webagent_provider_contracts::ResultV1> {
        crate::engine_components::provider_project(self.0, input, cancel).await
    }
}

/// One issue tracker entry per provider and cause, with an alert when it opens or comes back, at
/// most one a day; a passed test resolves the provider's entries. Neither names the tester.
/// Returns whether a problem was reported.
async fn tell_administrators(app: &App, tested: &Tested) -> anyhow::Result<bool> {
    let provider = tested.file.provider.as_str();
    let place = format!("provider test {provider}: ");
    if tested.outcome.passed {
        let note = format!("A later test passed with the model {}", tested.model);
        let tracker = Issues::open(&app.store.root).await?;
        tracker.settle_detected(&place, &note).await?;
        return Ok(false);
    }
    let (Some(problem), Some(step)) = (tested.problem, tested.outcome.failure()) else {
        return Ok(false);
    };
    let (cause, fix) = (problem.cause.name(), problem.cause.fix());
    let evidence = format!(
        "{} failed. {}. Model {}, address {}, api_style {}, people who met this: {}. Likely fix in \
         config/models/providers/{provider}.json: {fix}. \"listed\": false there hides the provider \
         from new choices",
        step.name,
        step.detail,
        tested.model,
        tested.file.base_url,
        json!(tested.file.api_style).as_str().unwrap_or("none"),
        problem.people,
    );
    let place = format!("{place}{cause}");
    let found = Detected {
        source: "a provider test",
        feature: "Models",
        kind: "bug",
        priority: "normal",
        place: &place,
        cause: "",
        evidence: &evidence,
        meta: &json!({"provider": provider}),
        open: Open::AtOnce,
        sighting: "",
    };
    let filed = Issues::open(&app.store.root)
        .await?
        .file_detected(&found, "", "system")
        .await?;
    if problem.alert && (filed["created"] == true || filed["came_back"] == true) {
        use webagent_notifications::alerts;
        if let Some(mut alert) = alerts::single(&alerts::Config::live(), "provider_test_failed") {
            alert.detail = Some(format!("{}: {cause}", tested.file.name));
            // The issue is filed, so the problem is reported either way.
            if let Err(error) =
                alerts::deliver(&app.store.app_pool, &alert, crate::now() as i64).await
            {
                tracing::warn!(%error, "Provider test alert not sent");
            }
        }
    }
    Ok(true)
}
