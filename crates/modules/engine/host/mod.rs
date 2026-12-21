//! Statically linked root composition of the Engine and existing foreign owners.
use crate::*;
mod modules;
mod native;
pub(crate) mod policy;
pub(crate) type Engine = webagent_engine::runtime::Runtime<
    crate::store::PortStore,
    loop_runtime::NativeSchemas,
    abilities::Catalog,
    tool_execution::NativeActions,
    shared_chat::EngineChat,
    modules::Modules,
    policy::NativePolicy,
>;
/// The Engine runtime for an `App` (a root trait: `App` lives in `webagent-app-state`).
pub(crate) trait EngineAppExt {
    fn engine(&self) -> Engine;
}
impl EngineAppExt for App {
    fn engine(&self) -> Engine {
        use webagent_engine::runtime::{Handles, Runtime};
        Runtime::new(
            Handles {
                runtime: self.runtime.clone(),
                runtime_path: self.runtime_path.clone(),
                compaction_config_path: self.compaction_config_path.clone(),
                control_dir: self.control_dir.clone(),
                gate: self.gate.clone(),
                active: self.active.clone(),
                slots: self.slots.clone(),
                ready: self.ready.clone(),
                stop: self.stop.clone(),
            },
            crate::store::PortStore(self.store.clone()),
            self.abilities.clone(),
            self.provider.clone(),
            self.refresh.clone(),
            self.login.clone(),
            self.chat_actor.clone(),
            self.chat_access.clone(),
            tool_execution::NativeActions,
            shared_chat::EngineChat,
            modules::Modules,
            policy::NativePolicy::new(self),
            self.tool_socket.clone(),
            self.build_socket.clone(),
        )
    }
}
