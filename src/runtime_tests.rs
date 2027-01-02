//! Runtime acceptance tests using isolated encrypted storage and a local provider fixture.
use super::*;
use axum::body::Body;
use axum::extract::State as AxumState;
use futures_util::StreamExt;
use tempfile::TempDir;
use tower::ServiceExt;

// Tests live in the file of the module that owns the behaviour; add new tests there (or in the
// owning module crate), never back in this file. fixtures_tests.rs holds the shared helpers
// (the `_tests.rs` name keeps it out of the route-registration guard, like every test file).
#[cfg(all(unix, feature = "administrator"))]
mod auditor_stop_tests;
mod fixtures_tests;
#[allow(unused_imports)]
pub(crate) use fixtures_tests::{
    ability_auth, ability_request, activate_codebase, admin_agent, background_execution_journey,
    background_journey_envelopes, background_journey_final, background_journey_request,
    background_journey_task, checkpoint_pre_tool, conversation, copy_live_context_fixture,
    copy_native, default_subscription_roster, enable_ability, execute_fixture_journey, fixture,
    fixture_model, fixture_uninitialized, grant_everywhere, grant_fixture_levels, grant_host_admin,
    guarded_fixture, guarded_turn, late_single_control_reply, late_single_tool_case,
    live_context_default_stack_journey, live_context_fixture_skill, mode_entry,
    native_ability_frames, native_call_suffix, native_catalog, new_cookie, queued, request_tools,
    running, selection_fixture, set_member_access, set_sharing, set_sharing_of, set_task_gate,
    set_tool_permission, share_chats, share_chats_of, shrink_to_base, standard_compaction_row,
    synthetic_codebase_admin, test_rpc_reply, visibility_fixture_ability_access,
    visibility_fixture_base_access, visibility_native_call, warm_failure, warm_stub,
    without_mode_entries, BackgroundJourneyRequest, BACKGROUND_JOURNEY_STAGE,
    COMPONENT_FAILURE_FENCE, TEST_TIMEOUT, WARM_ITEMS,
};

mod abilities_tests;
mod access_once_tests;
mod account_groups_tests;
mod account_lock_tests;
mod accounts_file_tests;
mod accounts_move_tests;
mod approvals_tests;
pub(crate) mod catalog_calls_tests;
mod catalog_switch_tests;
mod client_pass_tests;
mod client_people_list_tests;
mod client_suspension_tests;
mod context_tests;
mod gate_window_tests;
mod handover_tests;
mod live_access_statements_tests;
mod models_tests;
mod old_rights_tests;
mod outside_a2a_tests;
mod outside_asks_tests;
mod outside_callbacks_tests;
mod outside_calls_tests;
mod outside_mcp_tests;
mod outside_runs_tests;
mod outside_stop_tests;
mod outside_tools_tests;
mod outside_visitor_tests;
mod outside_waiting_tests;
mod own_accounts_tests;
pub(crate) use outside_runs_tests::{connected, connected_with_token, label_chat, switches};
mod browser_choice_tests;
mod browser_sign_ins_tests;
mod browser_visitors_tests;
mod publication_tests;
mod routes_tests;
mod runs_tests;
mod shared_approvals_tests;
mod shared_choices_tests;
mod shared_context_tests;
mod shared_modes_tests;
mod shared_people_tests;
mod shared_reader_tests;
mod shared_staff_calls_tests;
mod shared_staff_routes_tests;
mod shared_staff_tests;
mod shared_stops_tests;
mod statement_reduction_tests;
mod unreadable_account_tests;
mod unreadable_sweeps_tests;
