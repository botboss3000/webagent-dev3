//! The Test button's endpoint service: who may test, one test at a time per person, the record.
//! The host files the returned problem.
use super::selection::{byo_credential_permission, principal};
use super::{bad, conflict, Error};
use crate::custom::Custom;
use crate::provider::ProviderId;
use crate::provider_test::{self, Outcome, Problem};
use crate::{runtime::Runtime, storage::RuntimeStorage};
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::{Mutex, PoisonError};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    pub provider: ProviderId,
    pub api_key: String,
    pub model: String,
    /// The address and format, for the caller's own provider.
    #[serde(default)]
    pub custom: Option<Custom>,
}

/// A finished test and what the host does with it.
pub struct Tested {
    pub file: crate::providers::Provider,
    pub model: String,
    pub outcome: Outcome,
    /// Report this to administrators.
    pub problem: Option<Problem>,
    person: String,
    untested: bool,
}

impl Tested {
    /// The report failed: the same person's next test makes it again.
    ///
    /// # Errors
    /// The record could not be written.
    pub fn unreported(&self) -> anyhow::Result<()> {
        self.problem.map_or(Ok(()), |problem| {
            provider_test::unreported(&self.file, &self.person, problem)
        })
    }
    /// What the tester sees; `reported`: administrators were told of the problem.
    #[must_use]
    pub fn view(&self, reported: bool) -> Value {
        json!({"passed":self.outcome.passed,"steps":self.outcome.steps,
            "untested":self.untested,"reported":reported})
    }
}

static RUNNING: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// One person's running test.
struct Turn(String);

impl Turn {
    fn take(person: &str) -> Option<Self> {
        RUNNING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(person.to_owned())
            .then(|| Self(person.to_owned()))
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        RUNNING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
    }
}

/// Test a provider that has a settings file, or the caller's own one, with the caller's key; the
/// key is not kept. Only the caller learns how their own provider did.
///
/// # Errors
/// The caller's plan does not allow own keys, the input is invalid, or a test already runs.
pub async fn test<C: RuntimeStorage>(
    app: &Runtime<'_, C>,
    identity: Value,
    input: Input,
    discovery: &impl crate::discovery::ModelDiscovery,
    projection: &impl crate::transport::Projection,
) -> Result<Tested, Error> {
    let caller = principal(app, &identity).await?;
    if !caller.administrator() {
        byo_credential_permission(app, &caller).await?;
    }
    if !(8..=512).contains(&input.api_key.len())
        || !input.api_key.bytes().all(|b| b.is_ascii_graphic())
        || !crate::valid_model(&input.model)
    {
        return Err(bad("Enter an API key and a model to test"));
    }
    let own = match (input.provider == ProviderId::CUSTOM, input.custom) {
        (true, Some(custom)) => Some(super::selection::usable_custom(custom)?),
        (false, None) => None,
        _ => {
            return Err(bad(
                "An address belongs to a Custom provider, and only there",
            ))
        }
    };
    let (file, tokens) = if let Some(own) = &own {
        (own.file(), own.keyed(&input.api_key))
    } else {
        let file = crate::providers::file(input.provider)
            .ok()
            .flatten()
            .filter(|file| file.api_style.is_some())
            .ok_or_else(|| bad("This provider can't be tested"))?;
        (
            file,
            crate::provider::keyed(input.provider, &input.api_key)?,
        )
    };
    let _turn =
        Turn::take(&caller.user_id).ok_or_else(|| conflict("A test of yours is still running"))?;
    let outcome = provider_test::run(
        app.provider,
        projection,
        &file,
        &tokens,
        &input.model,
        discovery,
    )
    .await;
    let (problem, untested) = if let Some(own) = &own {
        let db = app.store.user_models(&caller.user_id).await?;
        if outcome.passed {
            let _guard = app.gate.lock().await;
            own.note_passed(&db).await?;
        }
        (None, own.untested(&db).await?)
    } else {
        let now = crate::health::now();
        let problem = provider_test::note(&file, &caller.user_id, &input.model, &outcome, now)?;
        (problem, provider_test::untested(&file))
    };
    Ok(Tested {
        file,
        model: input.model,
        outcome,
        problem,
        person: caller.user_id,
        untested,
    })
}
