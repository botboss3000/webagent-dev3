// The request extractor (one pinned catalog, runtime settings re-read, adoption records) is the
// app state's, so handlers in area crates get the same behaviour (root split, root-split-state).
pub(crate) use webagent_app_state::State;
