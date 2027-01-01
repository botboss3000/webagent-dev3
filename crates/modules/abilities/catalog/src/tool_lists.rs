//! Tool lists of compiled root adapters whose schemas live in tool folders. The adapters
//! (root crates/modules/*/host) use these as their `TOOLS`.

/// Agent management tools (crates/modules/abilities/host/agent_management.rs).
pub const AGENT_MANAGEMENT: &[&str] = &[
    "list_agent_templates",
    "list_my_agents",
    "get_agent",
    "list_agent_tools",
    "create_agent",
    "update_agent",
    "set_agent_tool",
    "edit_agent_prompt",
    "set_agent_ability",
    "manage_agent_skills",
    "manage_agent_chat_config",
    "manage_widget_triggers",
    "manage_session",
    "watch_sessions",
];
/// Image generation (crates/modules/media/host/image_generation.rs).
pub const IMAGE_GENERATION: &[&str] = &[webagent_media::image::TOOL];
/// Chat designer tools (crates/modules/chat/host/api/designer.rs, docs/designer-agent.md).
pub const DESIGNER: &[&str] = &[
    "designer_propose",
    "designer_read_element",
    "designer_add_picture",
];
/// Configuration controller tools (crates/modules/inference/host/tools.rs).
pub const CONFIG_CONTROLLER: &[&str] = &[
    "find_setting",
    "change_user_setting",
    "change_agent_setting",
    "change_app_setting",
];
/// Account tools (crates/modules/accounts/host/account_tools.rs, docs/account-ability.md).
pub const ACCOUNT: &[&str] = &[
    "read_account",
    "change_account",
    "end_account_access",
    "list_models",
    "change_model",
];
/// Web search and read (crates/modules/abilities/host/web_search.rs).
pub const WEB_SEARCH: &[&str] = &["web_search", "web_read"];
/// Widget Control (crates/modules/abilities/host/widget_control.rs).
pub const WIDGET_CONTROL: &[&str] = &["widget_status", "widget_settings_write", "widget_verify"];
