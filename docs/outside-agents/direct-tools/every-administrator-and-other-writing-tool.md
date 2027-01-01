---
title: "14. Every administrator and other writing tool, in Auto mode"
status: planned
summary: "14. Every administrator and other writing tool, in Auto mode, a part of Design: direct tool use ('act as the agent'), the run part"
index: false
---

# 14. Every administrator and other writing tool, in Auto mode

Part of [Design: direct tool use ("act as the agent"), the run part](../direct-tools.md).

Counted again today from the 307 definitions: 50 administrator tools (27 write, not critical; 4 critical; 19 read), 56 other writing tools not marked critical, 76 other critical tools (79 since the Account ability, 2026-12-30). Since that count (12-24), `prebuild_audit_dispute_result` was added (R3b) and `postbuild_audit_verdict` was removed with its ability (R7), and `mcp_call_tool` became critical (task shop-mcp-critical, counted in); the other numbers above are not recounted, but table 14.1 lists the tools as they are now.
The column shows Auto mode with the level's Tool guard **on** (C1). With the guard **off**, as for the Operator level of the default agent today, the critical tools marked "asks" run unasked as well.
Administrator tools exist only for an administrator on an administrator-owned agent. "On now" = the shared default agent. In Ask mode a tool also asks where its column "Operator / Member / Visitor" says so. A direct call to `build_status`, `build_edit` or `build_release` runs as `build_work`, so the row of `build_work` decides for them ([section 11](the-tools-this-caller-may-use.md)).

Writing tools that run without asking in Auto: guard on 83 (27 administrator + 56 other; 79 of them are offered to an outside agent), guard off every writing tool.

## 14.1 Administrator tools (all 50)

| Tool | Ability | Effect | Operator / Member / Visitor | Auto, Tool guard on | On now |
|---|---|---|---|---|---|
| agent_review | diagnostics | write | runs (live: asks) / off / off | **RUNS UNASKED** | no (tool off) |
| build_edit | host_admin | write | asks / off / off | **RUNS UNASKED** | yes |
| build_release | host_admin | write | asks / off / off | **RUNS UNASKED** | yes |
| build_work | host_admin | write | asks / off / off | **RUNS UNASKED** | yes |
| checkout_edit | codebase_admin | write | asks / asks / asks | **RUNS UNASKED** | no (tool off) |
| file_edit | codebase_admin | write | asks / asks / asks | **RUNS UNASKED** | yes |
| file_write | codebase_admin | write | asks / asks / asks | **RUNS UNASKED** | yes |
| git_tool | git_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| host_admin | host_admin | write | runs / off / off | **RUNS UNASKED** | yes |
| performance_work | native_tools | write | asks / off / off | **RUNS UNASKED** | ? |
| prebuild_audit_dispute_result | prebuild_audit | write | runs / runs / runs | **RUNS UNASKED** | no (ability off) |
| prebuild_audit_verdict | prebuild_audit | write | runs / runs / runs | **RUNS UNASKED** | no (ability off) |
| prompt_slot_write | codebase_admin | write | asks / asks / asks | **RUNS UNASKED** | no (tool off) |
| python | codebase_admin | write | asks / asks / asks | **RUNS UNASKED** | no (tool off) |
| resolve_conflict | git_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| shell | codebase_admin | write | off (live: asks) / off / off | **RUNS UNASKED** | yes |
| source_patch | native_tools | write | runs / runs / runs | **RUNS UNASKED** | ? |
| source_preview_start | git_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| source_preview_stop | git_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| source_rollback | git_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| source_site_create | git_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| steward_action | broker_steward | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| terminal_close | terminal_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| terminal_open | terminal_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| terminal_send | terminal_control | write | asks / off / off | **RUNS UNASKED** | no (ability off) |
| test_login | diagnostics | write | runs (live: asks) / off / off | **RUNS UNASKED** | no (ability off) |
| workspace_seed | native_tools | write | runs / runs / runs | **RUNS UNASKED** | ? |
| broker_events | broker_steward | read | runs / off / off | runs (read) | no (ability off) |
| broker_incidents | broker_steward | read | runs / off / off | runs (read) | no (ability off) |
| build_status | host_admin | read | runs / off / off | runs (read) | yes |
| file_list | codebase_admin | read | runs / runs / runs | runs (read) | yes |
| file_read | codebase_admin | read | runs / runs / runs | runs (read) | yes |
| file_search | codebase_admin | read | runs / runs / runs | runs (read) | yes |
| get_tunnel_url | remote_tunnel | read | runs / asks / asks | runs (read) | no (ability off) |
| prebuild_audit_task_view | prebuild_audit | read | runs / runs / runs | runs (read) | no (ability off) |
| prompt_slot_read | codebase_admin | read | runs (live: asks) / runs / runs | runs (read) | no (tool off) |
| read_diagnostics | diagnostics | read | runs (live: asks) / asks / asks | runs (read) | no (tool off) |
| repository_access | git_control | read | runs / asks / asks | runs (read) | no (ability off) |
| source_remote_read | git_control | read | asks / asks / asks | runs (read) | no (ability off) |
| source_review | native_tools | read | runs / runs / runs | runs (read) | ? |
| source_site_status | git_control | read | asks / asks / asks | runs (read) | no (ability off) |
| state_inspect | codebase_admin | read | runs (live: asks) / off / off | runs (read) | no (tool off) |
| terminal_list | terminal_control | read | runs / asks / asks | runs (read) | no (ability off) |
| terminal_read | terminal_control | read | runs / asks / asks | runs (read) | no (ability off) |
| terminal_wait | terminal_control | read | runs / asks / asks | runs (read) | no (ability off) |
| commit_and_push | git_control | write | asks / off / off | asks | no (ability off) |
| source_publish | git_control | write | asks / off / off | asks | no (ability off) |
| source_remote_commit | git_control | write | asks / off / off | asks | no (ability off) |
| start_tunnel | remote_tunnel | write | asks / off / off | asks | no (ability off) |
| user_message_send (added after the count) | user_messages | write | asks / off / off | asks | no (ability off) |

## 14.2 Every other tool that writes or is critical (133)

| Tool | Ability | Operator / Member / Visitor | Auto, Tool guard on | On now |
|---|---|---|---|---|
| attach_file | user_files | runs / runs / asks | **RUNS UNASKED** | no (ability off) |
| generate_image | image_generation | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| issue_manage | issue_reporting | runs / runs / asks | **RUNS UNASKED** | yes |
| issue_write | issue_reporting | runs / runs / runs | **RUNS UNASKED** | yes |
| main_notes_write | main_notes | runs / asks / asks | **RUNS UNASKED** | no (ability off) |
| manage_session | agent_management | asks / asks / asks | **RUNS UNASKED** | yes |
| offer_choices | reply_buttons | runs / runs / asks | **RUNS UNASKED** | no (ability off) |
| remember_automation_state | automation | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| sandbox_delete | sandbox | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| sandbox_file | sandbox | runs / runs / off | **RUNS UNASKED** | no (ability off) |
| sandbox_present | sandbox | runs / runs / off | **RUNS UNASKED** | no (ability off) |
| sandbox_python | sandbox | runs / runs / off | **RUNS UNASKED** | no (ability off) |
| sandbox_save | sandbox | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| sandbox_share | sandbox | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| sandbox_shell | sandbox | runs / runs / off | **RUNS UNASKED** | no (ability off) |
| save_file | user_files | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| script_run | scripts | runs / asks / asks | **RUNS UNASKED** | no (ability off) |
| script_save | scripts | runs / asks / asks | **RUNS UNASKED** | no (ability off) |
| set_app_view | app_control | runs / runs / asks | **RUNS UNASKED** | no (ability off) |
| start_session | agent_management | runs / runs / asks | **RUNS UNASKED** | yes |
| start_spawn | agent_management | runs / runs / asks | **RUNS UNASKED** | yes |
| stop_session | agent_management | asks / asks / asks | **RUNS UNASKED** | yes |
| sync_now | p2p | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| task_list_write | task_progress | runs / runs / runs | **RUNS UNASKED** | yes (core) |
| watch_sessions | agent_management | runs / runs / asks | **RUNS UNASKED** | yes |
| cf_cache_purge | cloudflare | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| cf_d1_write | cloudflare | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| cf_embed_snippet | cloudflare | runs / runs / off | **RUNS UNASKED** | no (ability off) |
| cf_kv_write | cloudflare | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| cf_pages_write | cloudflare | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| cf_queue_write | cloudflare | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| cf_r2_write | cloudflare | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| cf_workers_pull | cloudflare | runs / runs / off | **RUNS UNASKED** | no (ability off) |
| cf_workers_write | cloudflare | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| gh_issues_write | github | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| gh_pr_write | github | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| gh_pull | github | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| gl_issues_write | gitlab | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| gl_mr_write | gitlab | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| gl_pipeline_write | gitlab | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| gl_pull | gitlab | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| run_on_device | run_on_device | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| knowledge_file_delete | managed_knowledge_files | asks / off / off | **RUNS UNASKED** | no (ability off) |
| knowledge_file_save | managed_knowledge_files | asks / off / off | **RUNS UNASKED** | no (ability off) |
| memory | memory | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| sql_query | sql_databases | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| wiki_create | wiki_context | runs / asks / asks | **RUNS UNASKED** | no (ability off) |
| wiki_delete | wiki_context | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| wiki_restore | wiki_context | runs / asks / asks | **RUNS UNASKED** | no (ability off) |
| wiki_set_status | wiki_context | runs / asks / asks | **RUNS UNASKED** | no (ability off) |
| wiki_update | wiki_context | runs / asks / asks | **RUNS UNASKED** | no (ability off) |
| browser_input | browser_control | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| browser_sign_in | browser_control | asks / asks / off | **RUNS UNASKED** | no (ability off) |
| ssh_cancel_job | ssh_control | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| ssh_run_command | ssh_control | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| ssh_start_job | ssh_control | asks / asks / asks | **RUNS UNASKED** | no (ability off) |
| amazon_update_listing_price | amazon | asks / asks / asks | asks | no (ability off) |
| bigcommerce_create_checkout | bigcommerce | asks / asks / asks | asks | no (ability off) |
| btcpay_create_invoice | btcpay | asks / asks / asks | asks | no (ability off) |
| ebay_create_inventory_item | ebay | asks / asks / asks | asks | no (ability off) |
| ebay_create_offer | ebay | asks / asks / asks | asks | no (ability off) |
| ebay_end_offer | ebay | asks / asks / asks | asks | no (ability off) |
| etsy_create_draft_listing | etsy | asks / asks / asks | asks | no (ability off) |
| paypal_capture_order | paypal | asks / asks / asks | asks | no (ability off) |
| paypal_create_order | paypal | asks / asks / asks | asks | no (ability off) |
| square_create_payment_link | square | asks / asks / asks | asks | no (ability off) |
| stripe_create_checkout | stripe | asks / asks / asks | asks | no (ability off) |
| add_peer | p2p | asks / asks / asks | asks | no (ability off) |
| cancel_automation | automation | asks / asks / asks | asks | no (ability off) |
| change_account | account | runs / runs / off | asks | yes |
| change_model | account | runs / runs / off | asks | yes |
| end_account_access | account | runs / runs / off | asks | yes |
| change_agent_setting | config_controller | runs / runs / off | asks | no (ability off) |
| change_app_setting | config_controller | off (live: asks) / off / off | asks | no (ability off) |
| change_user_setting | config_controller | runs / runs / off | asks | no (ability off) |
| create_agent | agent_management | asks / asks / asks | asks | yes |
| delegate_to_agent | agent_management | asks / asks / asks | asks | yes |
| delete_webhook | webhooks | asks / asks / asks | asks | no (tool off) |
| edit_agent_prompt | agent_management | asks / asks / asks | asks | yes |
| edit_own_prompt | self_editing | asks / asks / asks | asks | no (tool off) |
| event_subscribe | automation | asks / asks / asks | asks | no (ability off) |
| event_unsubscribe | automation | asks / asks / asks | asks | no (ability off) |
| manage_agent_chat_config | agent_management | runs / runs / asks | asks | yes |
| manage_agent_skills | agent_management | asks / asks / asks | asks | yes |
| manage_widget_triggers | agent_management | asks / asks / asks | asks | yes |
| mcp_add_connection | mcp | asks / off / off | asks | no (ability off) |
| mcp_call_tool | mcp | asks / off / off | asks | no (ability off) |
| message_session | agent_management | runs / runs / asks | asks | yes |
| pause_automation | automation | asks / asks / asks | asks | no (ability off) |
| promote_spawn | agent_management | asks / asks / asks | asks | yes |
| register_user | base | asks / asks / asks | asks | no (tool off) |
| register_webhook | webhooks | asks / asks / asks | asks | no (tool off) |
| remind_me | automation | asks / asks / asks | asks | no (ability off) |
| remove_own_skill | self_editing | asks / asks / asks | asks | no (tool off) |
| remove_peer | p2p | asks / asks / asks | asks | no (ability off) |
| request_credential | credentials | runs / off / off (ledger rung, task widget-r1) | runs | no (off for members and visitors) |
| request_human | human_escalation | runs / runs / asks | asks | no (ability off) |
| resume_automation | automation | asks / asks / asks | asks | no (ability off) |
| run_automation_now | automation | asks / asks / asks | asks | no (ability off) |
| save_own_skill | self_editing | asks / asks / asks | asks | no (tool off) |
| schedule_task | automation | asks / asks / asks | asks | no (ability off) |
| set_agent_ability | agent_management | asks / asks / asks | asks | yes |
| set_agent_tool | agent_management | asks / asks / asks | asks | yes |
| staff_message_send | human_escalation | runs / runs / asks | asks | no (ability off) |
| staff_message_update | human_escalation | runs / off / off | asks | no (ability off) |
| update_agent | agent_management | asks / asks / asks | asks | yes |
| update_automation | automation | asks / asks / asks | asks | no (ability off) |
| cf_cache_purge_all | cloudflare | asks / asks / off | asks | no (ability off) |
| cf_dns_write | cloudflare | asks / asks / off | asks | no (ability off) |
| cf_pages_delete | cloudflare | asks / asks / off | asks | no (ability off) |
| cf_pages_deploy | cloudflare | asks / asks / off | asks | no (ability off) |
| cf_storage_delete | cloudflare | asks / asks / off | asks | no (ability off) |
| cf_workers_delete | cloudflare | asks / asks / off | asks | no (ability off) |
| cf_workers_release | cloudflare | asks / asks / off | asks | no (ability off) |
| gh_access_write | github | asks / asks / off | asks | no (ability off) |
| gh_branch_delete | github | asks / asks / off | asks | no (ability off) |
| gh_commit | github | asks / asks / off | asks | no (ability off) |
| gh_pr_create | github | asks / asks / off | asks | no (ability off) |
| gh_pr_merge | github | asks / asks / off | asks | no (ability off) |
| gh_releases_write | github | asks / asks / off | asks | no (ability off) |
| gh_repo_create | github | asks / asks / off | asks | no (ability off) |
| gl_access_write | gitlab | asks / asks / off | asks | no (ability off) |
| gl_branch_delete | gitlab | asks / asks / off | asks | no (ability off) |
| gl_commit | gitlab | asks / asks / off | asks | no (ability off) |
| gl_mr_create | gitlab | asks / asks / off | asks | no (ability off) |
| gl_mr_merge | gitlab | asks / asks / off | asks | no (ability off) |
| gl_releases_write | gitlab | asks / asks / off | asks | no (ability off) |
| gl_repo_create | gitlab | asks / asks / off | asks | no (ability off) |
| request_site | browser_control | runs / runs / off | asks | no (ability off) |
| save_site | browser_control | asks / off / off | asks | no (ability off) |
| ssh_delete_connection | ssh_control | asks / asks / asks | asks | no (ability off) |
| ssh_request_connection | ssh_control | asks / asks / asks | asks | no (ability off) |

What the table does not show: a tool can lead to another. `shell` and `python` can do almost anything the worker account can, so "source_publish asks" is weaker than it sounds. Outside agents have no second list of their own (C1);
a tool that should ask gets `record` `ledger_guarded` in its `tool.json`, for the app's own agent too (question 2 of the overview). `ssh_run_command` and `ssh_start_job` are not implemented yet, and `host_admin` changes wait for an administrator **unless an allow-all window is open** for the chat or for everyone (`build-service/host_helper.py:326, 1849`); then they run at once (risk 11 and question 2 of the overview). Those with the widest reach outside the app: `run_on_device`, `browser_input`,
`mcp_call_tool`, `sql_query`, `cf_workers_write`, `cf_pages_write`, `cf_d1_write`, `cf_r2_write`, `cf_kv_write`, `gh_pr_write`, `gl_pipeline_write`.
