//! Static Engine context/projection composition over the actual Models transport.
pub use crate::context::instructions::DEFAULT_INSTRUCTIONS;
use anyhow::Result;
use serde_json::Value;
use tokio_util::sync::CancellationToken;
pub use webagent_models::provider::{ProviderId, ProviderSelection};
pub use webagent_models::transport::{
    projection_id, typed_failure, typed_failure_after, ProviderFailure,
};
#[derive(Clone)]
pub struct Provider(pub(crate) webagent_models::transport::Provider);
impl std::ops::Deref for Provider {
    type Target = webagent_models::transport::Provider;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Default for Provider {
    fn default() -> Self {
        Self::new()
    }
}
impl Provider {
    pub fn new() -> Self {
        Self(webagent_models::transport::Provider::new())
    }
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test(endpoint: String) -> Self {
        Self(webagent_models::transport::Provider::for_test(endpoint))
    }
    pub fn transport(&self) -> &webagent_models::transport::Provider {
        &self.0
    }
    pub fn with_bridge(
        self,
        queue: std::sync::Arc<dyn webagent_models::transport::BridgeQueue>,
    ) -> Self {
        Self(self.0.with_bridge(queue))
    }
    #[must_use]
    pub fn with_recorder(self, recorder: webagent_models::transport::Recorder) -> Self {
        Self(self.0.with_recorder(recorder))
    }
    pub fn instructions_for_turn(pinned: &str) -> String {
        crate::context::instructions::instructions_for_turn(pinned)
    }
    pub fn instructions_for_snapshot(
        pinned: &str,
        root: &std::path::Path,
        source: Option<&std::path::Path>,
    ) -> Result<String> {
        crate::context::instructions::instructions_for_snapshot(pinned, root, source)
    }
}
struct EngineProjection<'a>(&'a std::path::Path);
impl webagent_models::transport::Projection for EngineProjection<'_> {
    fn project<'a>(
        &'a self,
        input: &'a webagent_provider_contracts::RequestV1,
        cancel: &'a CancellationToken,
    ) -> impl std::future::Future<Output = Result<webagent_provider_contracts::ResultV1>> + Send + 'a
    {
        crate::components::provider_project(self.0, input, cancel)
    }
}
pub struct CallDraft<'a>(webagent_models::transport::CallDraft<'a>);
impl<'a> CallDraft<'a> {
    pub fn new(
        selection: &'a ProviderSelection,
        input: Vec<Value>,
        tools: Vec<Value>,
        session: &'a str,
        instructions: &'a str,
    ) -> Self {
        Self(webagent_models::transport::CallDraft::new(
            selection,
            input,
            tools,
            session,
            instructions,
        ))
    }
    pub fn with_reasoning_effort(self, effort: Option<&'a str>) -> Self {
        Self(self.0.with_reasoning_effort(effort))
    }
    pub fn with_output_cap(self, cap: Option<usize>) -> Self {
        Self(self.0.with_output_cap(cap))
    }
    pub fn with_history(self, cache_key: Option<&'a str>, history: Value) -> Self {
        Self(self.0.with_history(cache_key, history))
    }
    pub fn with_fresh_history(self) -> Self {
        Self(self.0.with_fresh_history())
    }
    pub fn with_bridge_fork(self, fork: bool) -> Self {
        Self(self.0.with_bridge_fork(fork))
    }
    pub fn with_bridge_closing(self, closing: bool) -> Self {
        Self(self.0.with_bridge_closing(closing))
    }
    pub async fn prepare(
        self,
        root: &std::path::Path,
        cancel: &CancellationToken,
    ) -> Result<webagent_models::transport::call::ValidatedCall<'a>> {
        self.0.prepare(&EngineProjection(root), cancel).await
    }
    #[cfg(any(feature = "linked-context", test))]
    pub fn validate(self) -> Result<webagent_models::transport::call::ValidatedCall<'a>> {
        self.0.validate_with(webagent_provider_projection::project)
    }
}
