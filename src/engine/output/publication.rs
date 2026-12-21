//! Atomic Engine publication over the existing scoped Storage resources.
#[cfg(test)]
use crate::*;
#[cfg(test)]
pub async fn terminal(
    store: &Store,
    run: &mut Value,
    output: &[Value],
    text: &str,
    policy: &workflow::Policy,
) -> Result<()> {
    webagent_engine::publication::terminal(
        &webagent_engine::runtime::Scope::new(crate::store::PortStore(store.clone())),
        run,
        output,
        text,
        policy,
    )
    .await
}
