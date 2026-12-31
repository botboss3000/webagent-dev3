'use strict';
// The agents the app makes itself (the server's list: crates/modules/configuration/src/built_in.rs). They can't be archived,
// deleted or left; the two build agents also keep their names.
const BUILD_AGENTS = ['build_auditor', 'broker_steward'];
export const isBuiltIn = (id) => id === 'shared_default' || id === 'shared_designer' || BUILD_AGENTS.includes(id);
export const keepsName = (id) => BUILD_AGENTS.includes(id);
