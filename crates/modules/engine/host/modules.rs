//! Thin static Modules composition; authority and package locking remain the existing owner.
use crate::*;
#[derive(Clone)]
pub(crate) struct Modules;
impl webagent_engine::runtime::ports::ModuleBindings<crate::store::Store> for Modules {
    fn binding_valid<'a>(
        &'a self,
        store: &'a crate::store::Store,
        run: &'a Value,
    ) -> impl std::future::Future<Output = anyhow::Result<bool>> + Send + 'a {
        webagent_app_models::binding_checked(store, run)
    }
    fn binding_lease<'a>(
        &'a self,
        store: &'a crate::store::Store,
        run: &'a Value,
    ) -> impl std::future::Future<Output = Result<Option<std::fs::File>>> + Send + 'a {
        crate::modules::binding_lease_store(store, run)
    }
}
