//! Which routes the restricted credential kinds may call, decided by the identity middleware
//! from the matched route before any handler runs. Default deny: a chat-widget credential may
//! call only the routes listed with widget methods, and a read-only agent browser may read only
//! the GET routes marked readable. Person and test-persona sign-ins are decided by their role
//! (administrator routes check it), not by this table.
//!
//! Every route the app registers has exactly one row. `every_route_is_classified` reads the
//! router sources and fails the build when a route has no row (or a row has no route), so a new
//! route states which kinds may call it (build protocol A5).
use axum::http::Method;

/// One registered route pattern, exactly as `MatchedPath` reports it.
pub(crate) struct Route {
    pub(crate) path: &'static str,
    /// Methods a chat-widget credential may use ("" = refused for every method).
    widget: &'static str,
    /// Methods an opened handover page may use, for its own chat ("" = refused).
    page: &'static str,
    /// A read-only agent browser may GET it.
    agent_browser: bool,
    /// A browser checking its own draft for an administrator may GET it, besides what every agent
    /// browser reads.
    draft: bool,
    /// Outside the signed-in layer: public, or checked by its own credential (messaging
    /// bearer, browser extension, webhook). No widget or agent-browser identity is built there.
    /// Read by the classification test, which checks it against where the route is mounted.
    #[cfg_attr(not(test), allow(dead_code))]
    public: bool,
}
const fn widget(path: &'static str, methods: &'static str) -> Route {
    Route {
        path,
        widget: methods,
        page: "",
        draft: false,
        agent_browser: false,
        public: false,
    }
}
const fn both(path: &'static str, methods: &'static str) -> Route {
    Route {
        path,
        widget: methods,
        page: "",
        draft: false,
        agent_browser: true,
        public: false,
    }
}
const fn read(path: &'static str) -> Route {
    Route {
        path,
        widget: "",
        page: "",
        draft: false,
        agent_browser: true,
        public: false,
    }
}
const fn none(path: &'static str) -> Route {
    Route {
        path,
        widget: "",
        page: "",
        draft: false,
        agent_browser: false,
        public: false,
    }
}
const fn public(path: &'static str) -> Route {
    Route {
        path,
        widget: "",
        page: "",
        draft: false,
        agent_browser: false,
        public: true,
    }
}

impl Route {
    /// Also for the page a visitor opened with an outside agent's link
    /// (docs/outside-agents.md): what it takes to read that one chat, answer its open request,
    /// write and stop. The sign-in layer binds every one of these to the page's chat.
    const fn page(self, methods: &'static str) -> Self {
        Self {
            page: methods,
            ..self
        }
    }
    /// Also for an agent's browser that checks its own draft (docs/live-preview.md): what the
    /// agent, settings and administrator pages load. Never marked: passwords, keys, tokens,
    /// sign-ins, connections to other services, approvals, files, visitors' conversations.
    const fn draft(self) -> Self {
        Self {
            draft: true,
            ..self
        }
    }
}

/// The chat-widget allowlist comes first: what `web/embed/` and the chat panel it mounts call
/// with the widget's bearer credential, nothing more. Never on it: administrator routes,
/// settings, permissions, approval settings, account and billing, File Manager, terminal,
/// Host Admin, builds, feedback (`POST /feedback` is for app sign-ins), abilities, deleting
/// chats, opening a chat link, joining a chat as staff, the lists of chats staff may join and
/// messaging routes: nobody comes into somebody else's chat through a widget. Changing the
/// conversation's mode and model is allowed: their handlers accept only what the bound agent
/// offers, and administrators cannot sign in to a widget. `embed::scope_request` then binds
/// every session, run and approval to the widget's agent; the browser's own routes bind themselves.
pub(crate) const ROUTES: &[Route] = &[
    // The website's `signOut()`: ends this credential only.
    widget("/api/v3/embed/{id}/sign-out", "POST"),
    // The visitor's runs and the open conversation list (status poll every 3 s).
    both("/api/v3/user/status", "GET"),
    // List and start conversations; a new one is forced to the widget's agent.
    both("/api/v3/sessions", "GET POST"),
    // Conversation list search in the session dropdown.
    both("/api/v3/sessions/search", "GET"),
    // Open a conversation, follow it, and read its controls, usage and background state.
    both("/api/v3/sessions/{id}", "GET PATCH").page("GET"),
    // Session and message actions, by the person's member level (`embed::website_action`, user
    // decision 2026-12-23): the agent's design decides, on a website as in the app.
    widget("/api/v3/sessions/{id}/archive", "POST"),
    widget("/api/v3/sessions/{id}/unarchive", "POST"),
    widget("/api/v3/sessions/{id}/undo", "POST"),
    widget("/api/v3/sessions/{id}/fork", "POST"),
    widget("/api/v3/sessions/{id}/compact", "POST"),
    widget("/api/v3/sessions/{sid}/actions/{id}/resolve", "POST"),
    widget("/api/v3/sessions/{sid}/runs/{rid}/report", "POST"),
    both("/api/v3/sessions/{id}/tree", "GET"),
    both("/api/v3/models/agents/{id}/main-notes", "GET"),
    both("/api/v3/sessions/{id}/events", "GET").page("GET"),
    both("/api/v3/sessions/{id}/controls", "GET").page("GET"),
    // The Chat options panel changes the conversation's mode and model (read from controls).
    both("/api/v3/sessions/{id}/mode", "PUT"),
    widget("/api/v3/sessions/{id}/model", "PUT"),
    both("/api/v3/sessions/{id}/usage", "GET").page("GET"),
    both("/api/v3/sessions/{id}/background", "GET").page("GET"),
    both("/api/v3/sessions/{id}/first-message", "GET"),
    widget("/api/v3/sessions/{id}/visit", "POST").page("POST"),
    // The visitor's own Main Chat with the widget's agent (created the first time).
    widget("/api/v3/models/agents/{id}/main-chat/open", "POST"),
    // Send, and the follow-up queue's delivery choices for the visitor's own messages.
    widget("/api/v3/sessions/{id}/messages", "POST").page("POST"),
    widget("/api/v3/sessions/{id}/messages/{mid}/delivery", "PATCH"),
    widget("/api/v3/sessions/{id}/queue/resume", "POST"),
    // Stop everything in the conversation.
    widget("/api/v3/sessions/{id}/stop", "POST").page("POST"),
    // Answer or dismiss a form the agent showed in the conversation.
    widget("/api/v3/sessions/{id}/components/{cid}/answer", "POST").page("POST"),
    widget("/api/v3/sessions/{id}/components/{cid}/dismiss", "POST").page("POST"),
    // Attachments up and down (the embed fetches them with its bearer).
    widget("/api/v3/sessions/{id}/attachments", "POST").page("POST"),
    both("/api/v3/sessions/{id}/attachments/{aid}", "GET DELETE").page("GET"),
    both("/api/v3/sessions/{id}/attachments/{aid}/content", "GET").page("GET"),
    widget("/api/v3/sessions/{id}/attachments/{aid}/describe", "POST"),
    // Voice input.
    both("/api/v3/sessions/{id}/voice/capabilities", "GET"),
    widget("/api/v3/sessions/{id}/voice/audio", "POST"),
    // The conversation's recorded actions (read; resolving one is refused).
    both("/api/v3/sessions/{sid}/actions", "GET"),
    // The conversation's task list chip.
    both("/api/v3/sessions/{sid}/tasks", "GET POST"),
    // The improvement reports panel: the signed-in app only.
    none("/api/v3/sessions/{sid}/tracker"),
    // Shared-chat state, asking a person for help and answering the agent that asks for one.
    both("/api/v3/sessions/{sid}/sharing", "GET"),
    widget("/api/v3/sessions/{sid}/help", "POST DELETE"),
    widget("/api/v3/sessions/{sid}/help/answer", "POST"),
    // Links to the conversation, the people in it and what they write to each other.
    widget("/api/v3/sessions/{sid}/invitations", "POST"),
    widget("/api/v3/sessions/{sid}/invitations/{id}", "DELETE"),
    widget("/api/v3/sessions/{sid}/invitations/{id}/link", "POST"),
    widget("/api/v3/sessions/{sid}/people-invite", "PUT"),
    widget("/api/v3/sessions/{sid}/people-messages", "GET POST"),
    widget("/api/v3/sessions/{sid}/people-messages/read", "POST"),
    widget("/api/v3/sessions/{sid}/people/{user}", "DELETE"),
    // Cancel, recover, resume or retry the visitor's own run.
    widget("/api/v3/runs/{id}/{action}", "POST").page("POST"),
    // Answer the visitor's own approval prompt (not approval settings).
    widget("/api/v3/approvals/{id}/decision", "POST").page("POST"),
    // Answer the person's own "Send this issue report?" card.
    widget("/api/v3/sessions/{sid}/issue-reports/{id}", "POST"),
    // The bound agent's privacy mode before the first message (other agents refused).
    both("/api/v3/agents/{id}/access-summary", "GET"),
    // The Wiki reader opens an article the agent linked.
    both("/api/v3/wiki/articles/{slug}", "GET"),
    // The browser in the chat (docs/browser-page.md), with the bound agent only; the handlers
    // refuse visitors, who have none.
    widget("/api/v3/browser/page/engine/{name}", "GET"),
    widget("/api/v3/browser/page/hop", "POST"),
    widget("/api/v3/browser/page/rules", "POST"),
    widget("/api/v3/browser/page/socket", "POST"),
    widget("/api/v3/browser/page/work", "POST"),
    widget("/api/v3/browser/page/work/ack", "POST"),
    widget("/api/v3/browser/page/work/result", "POST"),
    // Everything else, in path order.
    none("/admin/events"),
    none("/admin/events/stream"),
    none("/api/v3/abilities").draft(),
    read("/api/v3/actions"),
    none("/api/v3/actions/{id}/resolve"),
    none("/api/v3/admin/ability-drift/dismiss"),
    none("/api/v3/admin/ability-drift").draft(),
    none("/api/v3/admin/ability-drift/rebuild"),
    none("/api/v3/admin/announcements").draft(),
    none("/api/v3/admin/announcements/audience"),
    none("/api/v3/admin/messages").draft(),
    none("/api/v3/admin/messages/{id}").draft(),
    none("/api/v3/admin/messages/{id}/close"),
    none("/api/v3/admin/messages/{id}/read"),
    none("/api/v3/admin/access/accounts").draft(),
    none("/api/v3/admin/access/accounts/{id}/profile"),
    none("/api/v3/admin/access/accounts/{id}"),
    // Administrators set an owner's catalog switch; the billing routes refuse widgets and agent
    // browsers in the handler too (a person's own plan).
    none("/api/v3/admin/access/accounts/{id}/catalog-models"),
    none("/api/v3/admin/billing").draft(),
    none("/api/v3/admin/billing/adjustments"),
    none("/api/v3/admin/billing/gift-allowances").draft(),
    none("/api/v3/admin/billing/gift-allowances/{user}"),
    none("/api/v3/admin/billing/held-payments/{held_id}"),
    none("/api/v3/admin/billing/prices").draft(),
    none("/api/v3/admin/billing/purchase-block/{user}/clear"),
    none("/api/v3/admin/billing/start"),
    none("/api/v3/billing").draft(),
    none("/api/v3/billing/link"),
    none("/api/v3/billing/rates"),
    // The agent owner's Dashboard and the Plan panel's tier: people only.
    none("/api/v3/agents/{id}/dashboard").draft(),
    none("/api/v3/plan"),
    // The agent owner's Guest archive: the owner's own store only, people only.
    none("/api/v3/guest-archives"),
    none("/api/v3/guest-archives/delete"),
    none("/api/v3/guest-archives/{id}"),
    none("/api/v3/guest-archives/{id}/download"),
    none("/api/v3/admin/access/accounts/{id}/email"),
    none("/api/v3/admin/access/accounts/{id}/password-reset"),
    none("/api/v3/admin/access/accounts/{id}/second-factors"),
    none("/api/v3/admin/access/accounts/{id}/sessions"),
    none("/api/v3/admin/access/accounts/{id}/sessions/{session_id}"),
    none("/api/v3/admin/access/client-accounts"),
    none("/api/v3/admin/access/client-accounts/{id}"),
    none("/api/v3/admin/access/guest-creations").draft(),
    none("/api/v3/admin/access/agents/{id}/ability-permissions").draft(),
    none("/api/v3/admin/access/agents/{id}/safety-check"),
    none("/api/v3/admin/access/agents/{id}/status").draft(),
    none("/api/v3/admin/access/agents/{id}/tool-callers").draft(),
    none("/api/v3/admin/access/agents/{id}/tool-permissions").draft(),
    none("/api/v3/admin/access/audit").draft(),
    none("/api/v3/admin/access/memberships/{user_id}/{agent_id}"),
    none("/api/v3/admin/access/page-policy").draft(),
    none("/api/v3/admin/access/registration").draft(),
    none("/api/v3/admin/access/tiers").draft(),
    none("/api/v3/admin/access/tiers/{id}"),
    none("/api/v3/admin/access/tiers/order"),
    none("/api/v3/admin/actions").draft(),
    none("/api/v3/admin/actions/{user}/{id}/resolve"),
    none("/api/v3/admin/alerts").draft(),
    none("/api/v3/admin/alerts/read"),
    none("/api/v3/admin/app-defaults/drafts").draft(),
    none("/api/v3/admin/app-defaults/file").draft(),
    none("/api/v3/admin/app-defaults/save"),
    none("/api/v3/admin/app-settings/encryption"),
    none("/api/v3/admin/builds").draft(),
    none("/api/v3/admin/builds/{job_id}/cancel"),
    none("/api/v3/admin/builds/{job_id}/extend-park"),
    none("/api/v3/admin/builds/{job_id}/audit-handover"),
    none("/api/v3/admin/builds/{job_id}/audit-now"),
    none("/api/v3/admin/builds/{job_id}/audit-switch"),
    none("/api/v3/admin/builds/{job_id}/audits").draft(),
    none("/api/v3/admin/builds/{job_id}/queue"),
    none("/api/v3/admin/builds/{job_id}/reconcile"),
    none("/api/v3/admin/builds/{job_id}/result").draft(),
    none("/api/v3/admin/builds/archived/{id}/restore"),
    none("/api/v3/admin/builds/leftovers/{id}/review"),
    none("/api/v3/admin/builds/scheduler"),
    none("/api/v3/admin/builds/steward/dismiss"),
    none("/api/v3/admin/builds/tasks/{task_id}/control"),
    none("/api/v3/admin/config-files").draft(),
    none("/api/v3/admin/config-files/{*path}").draft(),
    none("/api/v3/admin/configuration").draft(),
    none("/api/v3/admin/configuration/{id}").draft(),
    none("/api/v3/admin/context-compaction").draft(),
    none("/api/v3/admin/diagnostics"),
    none("/api/v3/admin/diagnostics/issues").draft(),
    none("/api/v3/admin/diagnostics/status").draft(),
    none("/api/v3/admin/engine-components").draft(),
    none("/api/v3/admin/engine-components/{id}"),
    none("/api/v3/admin/event-readers"),
    none("/api/v3/admin/event-readers/{id}"),
    none("/api/v3/admin/events"),
    none("/api/v3/admin/events/stream"),
    none("/api/v3/admin/guard/probe"),
    none("/api/v3/admin/host/allow"),
    none("/api/v3/admin/host/files/revoke"),
    none("/api/v3/admin/host/requests"),
    none("/api/v3/admin/host/requests/{id}/decision"),
    none("/api/v3/admin/lessons").draft(),
    none("/api/v3/admin/lessons/candidates"),
    none("/api/v3/admin/lessons/flags/{id}/decide"),
    none("/api/v3/admin/live-preview").draft(),
    none("/api/v3/admin/live-preview/bar").draft(),
    none("/api/v3/admin/loop-runtime").draft(),
    // Mail section: settings view and counts, and the test mail (administrators only).
    none("/api/v3/admin/mail"),
    none("/api/v3/admin/mail/test"),
    none("/api/v3/admin/push/new-key"),
    public("/api/v3/admin/messaging/sessions/{id}"),
    public("/api/v3/admin/messaging/sessions/{id}/messages"),
    public("/api/v3/admin/messaging/sessions"),
    none("/api/v3/admin/models/catalog/entries/{entry_id}/credential"),
    none("/api/v3/admin/models/catalog/entries/{entry_id}/credential/pending"),
    none("/api/v3/admin/models/catalog").draft(),
    none("/api/v3/admin/issues").draft(),
    none("/api/v3/admin/performance").draft(),
    none("/api/v3/admin/performance/summary"),
    none("/api/v3/admin/issues/manage"),
    none("/api/v3/admin/issues/write"),
    none("/api/v3/admin/issues/{id}").draft(),
    none("/api/v3/admin/issues/{id}/proposal"),
    // New ability on an agent's Abilities page (docs/ability-proposals.md).
    none("/api/v3/ability-proposals"),
    // A signed-in page's own script errors; not for widgets or agent browsers.
    // The Chat designer's hidden session for one element (docs/designer-agent.md).
    none("/api/v3/designer").draft(),
    none("/api/v3/designer/sessions"),
    none("/api/v3/diagnostics/script-errors"),
    none("/api/v3/admin/models/catalog/history").draft(),
    none("/api/v3/admin/models/catalog/local-models").draft(),
    none("/api/v3/admin/models/catalog/preview"),
    none("/api/v3/admin/models/catalog/publish"),
    none("/api/v3/admin/models/catalog/rollback"),
    none("/api/v3/admin/models/catalog/validate"),
    none("/api/v3/admin/modules").draft(),
    none("/api/v3/admin/modules/{id}"),
    none("/api/v3/admin/opt-in-tests"),
    none("/api/v3/admin/production").draft(),
    none("/api/v3/admin/production/{release_id}/decision"),
    none("/api/v3/admin/publication/status").draft(),
    none("/api/v3/admin/services/boot_orphan_resume").draft(),
    none("/api/v3/admin/supply-chain").draft(),
    none("/api/v3/admin/system/admission").draft(),
    none("/api/v3/admin/system/capacity").draft(),
    none("/api/v3/admin/system/dashboard").draft(),
    none("/api/v3/admin/system/loops").draft(),
    none("/api/v3/admin/system/memory/release"),
    none("/api/v3/admin/system/dashboard/{section}").draft(),
    none("/api/v3/admin/system/{metric}").draft(),
    none("/api/v3/admin/system/revision-shadow").draft(),
    none("/api/v3/admin/system/summary").draft(),
    none("/api/v3/admin/usage/models/analytics").draft(),
    none("/api/v3/admin/usage/models/totals").draft(),
    none("/api/v3/admin/usage/models/undo"),
    none("/api/v3/agents/{id}/abilities/{ability}/settings"),
    read("/api/v3/agents/{id}/abilities/{ability}/skill-content"),
    read("/api/v3/agents/{id}/abilities/{ability}/skills/{skill}/content"),
    none("/api/v3/agents/{id}/abilities/{ability}/skills/{skill}/visibility"),
    none("/api/v3/agents/{id}/abilities/{ability}/skill-visibility"),
    none("/api/v3/agents/{id}/abilities/{ability}/tools/{tool}/execution"),
    none("/api/v3/agents/{id}/abilities/{ability}/tools/{tool}/mode"),
    none("/api/v3/agents/{id}/abilities/{ability}/tools/{tool}/result-deduplication"),
    read("/api/v3/agents/{id}/abilities/{ability}/tools/{tool}/skill-content"),
    read("/api/v3/agents/{id}/abilities/effective"),
    read("/api/v3/agents/{id}/abilities"),
    none("/api/v3/agents/{id}/ability-permissions"),
    read("/api/v3/agents/{id}/actions"),
    read("/api/v3/agents/{id}/allowance"),
    none("/api/v3/agents/{id}/capability-ladder"),
    none("/api/v3/agents/{id}/capability-levels/{level}"),
    none("/api/v3/agents/{id}/chat-config/{document}").draft(),
    none("/api/v3/agents/{id}/chat-images").draft(),
    none("/api/v3/agents/{id}/chat-images/{image}"),
    read("/api/v3/agents/{id}/context-composition"),
    read("/api/v3/agents/{id}/context-composition/revision"),
    none("/api/v3/agents/{id}/client-pass"),
    none("/api/v3/agents/{id}/client-pass/keys"),
    none("/api/v3/agents/{id}/client-pass/keys/{kid}"),
    none("/api/v3/agents/{id}/embed").draft(),
    none("/api/v3/agents/{id}/embed/triggers").draft(),
    none("/api/v3/agents/{id}/mcp/connections/{connection}"),
    none("/api/v3/agents/{id}/mcp"),
    none("/api/v3/agents/{id}/mcp/inspect"),
    none("/api/v3/agents/{id}/mcp/search"),
    read("/api/v3/agents/{id}/members"),
    none("/api/v3/agents/{id}/members/{user}/capability-level"),
    none("/api/v3/agents/{id}/model").draft(),
    none("/api/v3/agents/{id}/repository-connections/{connection}"),
    none("/api/v3/agents/{id}/repository-connections"),
    none("/api/v3/agents/{id}/saved-approvals"),
    none("/api/v3/agents/{id}/saved-approvals/{entry}"),
    read("/api/v3/agents/{id}/saved-scripts"),
    none("/api/v3/agents/{id}/saved-scripts/proposals/{proposal}"),
    none("/api/v3/agents/{id}/saved-scripts/scripts/{name}"),
    none("/api/v3/agents/{id}/shared-people").draft(),
    none("/api/v3/agents/{id}/shared-sessions"),
    // The Shop connection: its owner or an operator, signed in as themselves (docs/shop.md).
    none("/api/v3/agents/{id}/shop"),
    none("/api/v3/agents/{id}/shop/test"),
    read("/api/v3/agents/{id}/slots"),
    none("/api/v3/agents/{id}/tool-use").draft(),
    read("/api/v3/agents/{id}/slots/{name}"),
    none("/api/v3/agents/{id}/slots/{name}/versions").draft(),
    none("/api/v3/agents/{id}/slots/{name}/versions/{seq}").draft(),
    none("/api/v3/agents/{id}/slots/{name}/versions/{seq}/restore"),
    none("/api/v3/agents/{id}/source-control/sites"),
    none("/api/v3/agents/{id}/source-control/sites/{site}"),
    read("/api/v3/agents/{id}/ui-elements"),
    none("/api/v3/agents/{id}/ui-elements/{scope}/{name}"),
    public("/api/v3/auth/access-mode"),
    none("/api/v3/auth/change-password"),
    // Own email address: people only (guests, test personas refused in the handler).
    none("/api/v3/auth/email"),
    none("/api/v3/auth/email/resend"),
    // A mailed verification link, opened signed out or in another browser.
    public("/api/v3/auth/email/verify"),
    // Forgotten password: ask for a link, then choose a new password from it (signed out).
    public("/api/v3/auth/password-reset"),
    public("/api/v3/auth/password-reset/confirm"),
    // The second sign-in step after a correct password (signed out; a step token, no cookie).
    public("/api/v3/auth/login/second-factor"),
    public("/api/v3/auth/login/second-factor/passkey-options"),
    // Passkey sign-in alone (signed out; no credential list, no username).
    public("/api/v3/auth/passkeys/login/options"),
    public("/api/v3/auth/passkeys/login/finish"),
    // Re-authentication and the authenticator: people only (guests, test personas refused).
    none("/api/v3/auth/reauth"),
    none("/api/v3/auth/second-factors"),
    none("/api/v3/auth/totp/setup"),
    none("/api/v3/auth/totp/enable"),
    none("/api/v3/auth/totp"),
    none("/api/v3/auth/recovery-codes"),
    // Passkeys: people only (guests, test personas refused in the handler).
    none("/api/v3/auth/reauth/passkey-options"),
    none("/api/v3/auth/passkeys"),
    none("/api/v3/auth/passkeys/register/options"),
    none("/api/v3/auth/passkeys/register/finish"),
    none("/api/v3/auth/passkeys/{id}"),
    public("/api/v3/auth/guest-login"),
    public("/api/v3/auth/login"),
    none("/api/v3/auth/logout"),
    read("/api/v3/auth/me"),
    none("/api/v3/auth/profile"),
    public("/api/v3/auth/register"),
    read("/api/v3/auth/session-policy"),
    none("/api/v3/auth/sessions"),
    none("/api/v3/auth/sessions/{id}"),
    public("/api/v3/auth/setup-admin"),
    public("/api/v3/auth/setup-status"),
    // Own time zone: people only (guests refused in the handler).
    none("/api/v3/auth/time-zone"),
    read("/api/v3/auth/ui-config"),
    public("/api/v3/browser/ack"),
    none("/api/v3/browser/consents"),
    none("/api/v3/browser/consents/{id}"),
    none("/api/v3/browser/devices"),
    none("/api/v3/browser/devices/{id}"),
    none("/api/v3/browser/link-code"),
    public("/api/v3/browser/link"),
    public("/api/v3/browser/page/live"),
    public("/api/v3/browser/next"),
    public("/api/v3/browser/result"),
    public("/api/v3/browser/sign-in"),
    // The Browser page: signed-in people only, with their agent (docs/browser-page.md).
    none("/api/v3/browser/page/sign-in"),
    none("/api/v3/browser/site-request"),
    none("/api/v3/browser/sites"),
    none("/api/v3/browser/sites/{id}"),
    public("/api/v3/browser/unlink"),
    none("/api/v3/builds/tasks/{task_id}"),
    public("/api/v3/chat-invitations/preview"),
    none("/api/v3/chat-invitations/redeem"),
    none("/api/v3/config/apply"),
    none("/api/v3/config/propose"),
    read("/api/v3/config/settings"),
    none("/api/v3/control"),
    none("/api/v3/core/vault/{sid}/{name}").page("POST DELETE"),
    read("/api/v3/git-hosts/grants").page("POST"),
    none("/api/v3/git-hosts/grants/dismiss").page("POST"),
    none("/api/v3/git-hosts/grants/{id}").page("DELETE"),
    // "Let it continue" after a Stop, for the person of that chat.
    none("/api/v3/outside-agents/chats/{sid}/continue").page("POST"),
    // The picture of the app that asks, for the page behind its link.
    none("/api/v3/outside-agents/chats/{sid}/icon").page("GET"),
    // The person's own connections of outside agents, and cancelling one.
    none("/api/v3/outside-connections"),
    none("/api/v3/outside-connections/{id}"),
    // Fixed tokens of the person, and the connections with one agent (docs/outside-agents/tokens.md).
    none("/api/v3/outside-tokens"),
    none("/api/v3/outside-tokens/ways/{agent}"),
    none("/api/v3/outside-tokens/{id}/replace"),
    none("/api/v3/outside-agents/agents/{agent}/connections"),
    none("/api/v3/outside-agents/agents/{agent}/connections/{id}"),
    none("/api/v3/git-hosts/access"),
    none("/api/v3/git-hosts/credentials/{name}/check"),
    none("/api/v3/git-hosts/credentials/{name}"),
    public("/api/v3/core/webhook-receive/{id}"),
    none("/api/v3/core/webhooks/{id}/setup"),
    none("/api/v3/core/webhooks/{id}/token"),
    none("/api/v3/core/webhooks/{id}/token/show"),
    read("/api/v3/diagnostics/ui-trace/config"),
    none("/api/v3/diagnostics/ui-trace/events"),
    none("/api/v3/embed/authorize"),
    none("/api/v3/embed/challenges/{id}"),
    none("/api/v3/embed/credentials/{id}"),
    public("/api/v3/embed/{id}/challenge"),
    public("/api/v3/embed/{id}/descriptor"),
    public("/api/v3/embed/{id}/guest"),
    public("/api/v3/embed/{id}/identify"),
    public("/api/v3/embed/{id}/resume"),
    public("/api/v3/embed/redeem"),
    none("/api/v3/feedback"),
    none("/api/v3/file-manager"),
    public("/api/v3/harness-bridge/ack"),
    public("/api/v3/harness-bridge/harness-bridge.py"),
    public("/api/v3/harness-bridge/next"),
    public("/api/v3/harness-bridge/pair"),
    public("/api/v3/harness-bridge/progress"),
    public("/api/v3/harness-bridge/reply"),
    none("/api/v3/messages"),
    none("/api/v3/models/agents/{agent}/main-notes/proposals/{id}"),
    none("/api/v3/models/agents/{agent}/main-notes/topics/{id}/delete"),
    read("/api/v3/models/agents"),
    none("/api/v3/models/agents/{id}/accounts"),
    none("/api/v3/models/agents/{id}/adoptions"),
    none("/api/v3/models/agents/{id}/credentials"),
    none("/api/v3/models/agents/{id}/credentials/load"),
    none("/api/v3/models/agents/{id}"),
    read("/api/v3/models/agents/{id}/identity"),
    read("/api/v3/models/agents/{id}/main-chat"),
    read("/api/v3/models/agents/{id}/members"),
    none("/api/v3/models/agents/{id}/model-draft"),
    none("/api/v3/models/agents/{id}/model-draft/discard"),
    none("/api/v3/models/agents/{id}/model-draft/keys/{connection_id}"),
    none("/api/v3/models/agents/{id}/model-draft/publish"),
    none("/api/v3/models/agents/{id}/remove"),
    none("/api/v3/models/agents/{id}/review-test"),
    none("/api/v3/models/agents/{id}/reviews").draft(),
    none("/api/v3/models/agents/{id}/reviews/{row}"),
    none("/api/v3/models/agents/{id}/unarchive"),
    none("/api/v3/models/bridge/clients"),
    none("/api/v3/models/bridge/clients/{client}"),
    none("/api/v3/models/bridge/pairing"),
    none("/api/v3/models/bridge/{provider}/clients/{client}"),
    none("/api/v3/models/bridge/{provider}/clients"),
    none("/api/v3/models/bridge/{provider}/pairing"),
    read("/api/v3/models/catalog"),
    none("/api/v3/models/connections/authorization/pending"),
    none("/api/v3/models/connections/{id}/api-key"),
    none("/api/v3/models/connections/{id}/authorization"),
    none("/api/v3/models/connections/{id}/authorization/reset"),
    none("/api/v3/models/connections/{id}"),
    none("/api/v3/models/connections/{id}/models"),
    none("/api/v3/models/connections/subscription/reset"),
    none("/api/v3/models/discovery"),
    none("/api/v3/models/health/check"),
    none("/api/v3/models/health/clear"),
    none("/api/v3/models/me/catalog/default"),
    none("/api/v3/models/me/connections/{id}/authorization"),
    none("/api/v3/models/me/connections/{id}/authorization/reset"),
    none("/api/v3/models/me/connections/{id}/discover"),
    none("/api/v3/models/me/connections/{id}/key"),
    none("/api/v3/models/me/catalog/entries/{entry}"),
    read("/api/v3/models/me/catalog"),
    none("/api/v3/models/me/models").draft(),
    none("/api/v3/models/me/credentials"),
    none("/api/v3/models/me/credentials/load"),
    none("/api/v3/models/providers/test"),
    read("/api/v3/models/providers"),
    read("/api/v3/modules/{id}/assets/{asset}"),
    none("/api/v3/modules/{id}/call"),
    read("/api/v3/modules/{id}/status"),
    read("/api/v3/notices"),
    none("/api/v3/notices/check"),
    none("/api/v3/notices/read"),
    public("/api/v3/pages/catalog"),
    public("/api/v3/plans"),
    none("/api/v3/provider/login"),
    none("/api/v3/provider/logout"),
    // Browser notifications on a person's own devices (webagent-push). The stop route needs no
    // sign-in: knowing a push address is the proof, and it can only silence that device.
    none("/api/v3/push"),
    none("/api/v3/push/device"),
    none("/api/v3/push/devices"),
    none("/api/v3/push/devices/{id}"),
    public("/api/v3/push/stop"),
    // The side menu's unread counts and who waits for the caller as staff: their own sign-in only.
    none("/api/v3/notifications/counts").draft(),
    // What agents did and what the person wants to hear about: their own sign-in only.
    none("/api/v3/notifications/agents"),
    none("/api/v3/notifications/agents/later"),
    none("/api/v3/notifications/agents/read"),
    none("/api/v3/notifications/choices"),
    none("/api/v3/notifications/fresh"),
    // Messages between a user and the administrators (webagent-app-messages).
    none("/api/v3/team-announcements/{number}"),
    none("/api/v3/team-announcements/{number}/read"),
    none("/api/v3/team-messages"),
    none("/api/v3/team-messages/{id}"),
    none("/api/v3/team-messages/{id}/read"),
    none("/api/v3/staff-requests"),
    none("/api/v3/sessions/{id}/abilities/{ability_id}"),
    // The person's browser choice for the chat (Browser Control's `both`); signed-in people only.
    none("/api/v3/sessions/{id}/browser"),
    none("/api/v3/sessions/group"),
    read("/api/v3/sessions/{id}/abilities"),
    read("/api/v3/sessions/{id}/activity"),
    none("/api/v3/sessions/{id}/callback"),
    read("/api/v3/sessions/{id}/memories"),
    none("/api/v3/sessions/{id}/memories/{mid}"),
    read("/api/v3/sessions/{id}/messaging-routes"),
    none("/api/v3/sessions/{id}/messaging-routes/{target}"),
    none("/api/v3/sessions/{id}/runs/{run}/context-remedy"),
    none("/api/v3/sessions/{id}/source-review"),
    none("/api/v3/sessions/{id}/state-inspect"),
    none("/api/v3/sessions/{id}/voice/reply"),
    none("/api/v3/sessions/{id}/audit-launches"),
    none("/api/v3/sessions/{sid}/administrator/artifacts/{id}"),
    none("/api/v3/sessions/{sid}/administrator/notices"),
    none("/api/v3/sessions/{sid}/administrator/notices/{id}/review"),
    read("/api/v3/sessions/{sid}/background-tasks/{task_id}"),
    none("/api/v3/sessions/{sid}/build-tasks/clear"),
    read("/api/v3/sessions/{sid}/build-tasks"),
    none("/api/v3/sessions/{sid}/build-tasks/{task_id}/audit-rerun"),
    none("/api/v3/sessions/{sid}/build-tasks/{task_id}/cancel"),
    none("/api/v3/sessions/{sid}/build-tasks/{task_id}/clear"),
    read("/api/v3/sessions/{sid}/build-tasks/{task_id}"),
    none("/api/v3/sessions/{sid}/build-tasks/{task_id}/jobs/{job_id}/stop"),
    read("/api/v3/sessions/{sid}/issues"),
    none("/api/v3/sessions/{sid}/join"),
    none("/api/v3/sessions/{sid}/queued/{message_id}"),
    read("/api/v3/sessions/{sid}/runs/{rid}/diagnostics/context/{attempt_id}"),
    read("/api/v3/sessions/{sid}/runs/{rid}/diagnostics"),
    read("/api/v3/sessions/{sid}/runs/{rid}/logs"),
    read("/api/v3/sessions/{sid}/runs/{rid}/progress"),
    read("/api/v3/sessions/{sid}/ui-elements/{scope}/{name}/frame"),
    read("/api/v3/sessions/{sid}/ui-elements/{scope}/{name}"),
    none("/api/v3/sessions/{sid}/page-preview"),
    read("/api/v3/sessions/stats"),
    // The More shelf's sub-agent tree: the agent's browser may read it; the chat widget may
    // not (its credential sees no other session of the account).
    none("/api/v3/settings"),
    none("/api/v3/status").draft(),
    read("/api/v3/storage/cleanup-policy"),
    none("/api/v3/storage/cleanup"),
    none("/api/v3/storage/compact"),
    read("/api/v3/storage"),
    read("/api/v3/storage/sessions"),
    read("/api/v3/usage/models/analytics"),
    none("/api/v3/usage/models/reset"),
    read("/api/v3/usage/models/totals"),
    none("/api/v3/usage/models/undo"),
    read("/api/v3/user/agent-page-favorites"),
    read("/api/v3/user/app-page-favorites"),
    read("/api/v3/user/agent-sidebar"),
    read("/api/v3/voice/samples/{voice}"),
    none("/api/v3/wiki/articles"),
    read("/api/v3/wiki/articles/{slug}/backlinks"),
    read("/api/v3/wiki/articles/{slug}/history"),
    read("/api/v3/wiki"),
    read("/api/v3/wiki/revisions/{id}"),
    read("/api/v3/wiki/search"),
    none("/api/v3/workflow/policy").draft(),
    public("/app"),
    public("/agent/{agent}"),
    public("/agent/{agent}/{page}"),
    public("/agent/{agent}/chat/{session}"),
    // Always 404: the new shell is served only at /app.
    public("/web/index.html"),
    public("/config/ui/{*path}"),
    public("/config/web/chat/{file}"),
    public("/config/web/{*path}"),
    public("/chat-images/{agent}/{file}"),
    public("/embed/{id}"),
    public("/panel"),
    public("/"),
    public("/health/live"),
    public("/health/ready"),
    // Outside agents: each request brings the token of its connection, checked in the handler.
    public("/agent/{agent}/mcp"),
    public("/mcp"),
    // Outside agents' apps introduce themselves and prove a code or token they hold.
    public("/.well-known/oauth-protected-resource/{*path}"),
    public("/.well-known/oauth-authorization-server"),
    public("/api/v3/handover/inspect"),
    public("/api/v3/handover/open"),
    public("/api/v3/handover/visit"),
    public("/api/v3/handover/waiting"),
    public("/handover"),
    public("/oauth/register"),
    public("/oauth/token"),
    public("/oauth/revoke"),
    // An agent over A2A: its card is for everyone, its address takes an outside agent's token.
    public("/agent/{agent}/a2a"),
    public("/agent/{agent}/a2a/.well-known/agent-card.json"),
    // The page where a person allows an outside agent, and what it shows.
    public("/oauth/authorize"),
    public("/api/v3/oauth/consent/preview"),
    // The agents a person may choose there, and the picture of the app that asks.
    public("/api/v3/oauth/consent/icon"),
    // The short name in a shared chat link: only for visitors' agents without a sign-in.
    public("/api/v3/agent-names/{name}"),
    // Continue without an account; the handler asks for the page's own origin.
    public("/api/v3/oauth/consent/visitor"),
    // Allow: a person's own sign-in only (guests and other credentials refused in the handler).
    none("/api/v3/oauth/consent/approve"),
    public("/robots.txt"),
    public("/sitemap.xml"),
    public("/wiki"),
    public("/wiki/{slug}"),
];

impl Route {
    /// The methods a chat-widget credential may use on this route.
    pub(crate) fn widget_methods(&self) -> impl Iterator<Item = &'static str> {
        self.widget.split_whitespace()
    }
}

fn find(matched: &str) -> Option<&'static Route> {
    ROUTES.iter().find(|route| route.path == matched)
}

fn listed(methods: &str, method: &Method) -> bool {
    let method = if method == Method::HEAD {
        "GET"
    } else {
        method.as_str()
    };
    methods.split_whitespace().any(|allowed| allowed == method)
}

/// Whether a chat-widget credential may call `method` on the matched route. An unmatched or
/// unknown route is refused.
pub(crate) fn widget_may(method: &Method, matched: Option<&str>) -> bool {
    matched
        .and_then(find)
        .is_some_and(|route| listed(route.widget, method))
}

/// The same for the page a visitor opened with an outside agent's link.
pub(crate) fn page_may(method: &Method, matched: Option<&str>) -> bool {
    matched
        .and_then(find)
        .is_some_and(|route| listed(route.page, method))
}

/// Whether a read-only agent browser may read the matched route (its method rule refuses
/// every write first). An unmatched or unknown route is refused.
pub(crate) fn agent_browser_may_read(matched: Option<&str>) -> bool {
    matched
        .and_then(find)
        .is_some_and(|route| route.agent_browser)
}

/// Whether a browser that checks its own draft may read `path`, which matched `matched`: what an
/// agent browser reads plus the routes marked `draft`, and of conversations only the `own` ones
/// (their list stays, its search does not: it quotes them).
pub(crate) fn draft_browser_may_read(
    matched: Option<&str>,
    path: &str,
    own: &serde_json::Value,
) -> bool {
    let Some(route) = matched.and_then(find) else {
        return false;
    };
    if !(route.agent_browser || route.draft) || route.path == "/api/v3/sessions/search" {
        return false;
    }
    if !route.path.contains("/sessions/{") {
        return true;
    }
    let asked = path
        .split_once("/sessions/")
        .and_then(|(_, rest)| rest.split('/').next());
    asked.is_some_and(|asked| {
        own.as_array()
            .is_some_and(|own| own.iter().any(|sid| sid == asked))
    })
}

#[cfg(test)]
#[path = "credential_routes_tests.rs"]
pub(crate) mod tests;
