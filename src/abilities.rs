//! Abilities infrastructure composition. The native host (`NativeHost`), the catalog type and
//! the live ability edit checks live in `webagent_native_catalog::abilities` (root split 3b,
//! release 5); the root keeps these names.
pub(crate) use webagent_native_catalog::abilities::{
    live_edit_problems, near_word, public_context, search_words, Catalog, NativeHost,
};
