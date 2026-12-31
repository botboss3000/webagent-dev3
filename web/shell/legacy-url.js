// Old /app links in the new shell: the old app routed with query parameters (?tab=builds,
// ?tab=app&appView=models, ?tab=agents&agent=X&agentView=abilities, ?session_id=…,
// ?chat_invite=…). legacyRoute() turns them into this shell's hash route and the session to open,
// so bookmarks, notifications and invitation links keep working once /app serves this shell.

const TABS = {
  builds: '/admin/builds',
  // Host Admin is part of the Builds page.
  'host-admin': '/admin/builds',
  account: '/account',
  // Manage account's former name; a payment page set up long ago still returns to it.
  profile: '/account',
  notifications: '/notifications',
  'session-metrics': '/session-metrics',
  wiki: '/wiki',
  // The Automations module page (#433); app-control's 'automation' destination still opens ?tab=automation.
  automation: '/automations',
  // The read-only Components page (no data, no actions); agent browsers may open it.
  components: '/admin/components',
};
// App sub-pages whose new route differs from their old id; the rest keep their id.
const APP_VIEWS = { files: 'file-manager', config: 'dashboard', models: 'model-catalog' };
// Agent pages that moved: their old id -> the page that holds them now.
export const PAGES_MOVED = new Map([
  ['guest-archive', 'members'],
  ['identity', 'chat-designer'],
]);
// Agent pages whose new id differs from the old agentView value; the Config directory is gone
// (an empty page id opens the agent's landing page).
const AGENT_VIEWS = { model: 'agent-models', config: '', ...Object.fromEntries(PAGES_MOVED) };
// The former Identity page's sections (?identitySection=), by the page that holds each now.
export const IDENTITY_MOVED = new Map([
  ['profile', 'dashboard'],
  ['archive-delete', 'dashboard'],
  ['member-access', 'members'],
  ['shared-conversations', 'connections'],
  ['chat-designer', 'chat-designer'],
  ['chat-configurator', 'chat-designer'],
  ['website-chat-widget', 'embedding'],
  ['chat-modes', 'agent-models'],
  ['final-response', 'agent-models'],
  ['voice-output', 'agent-models'],
  ['review-incoming-messages', 'agent-models'],
  ['instructions', 'abilities'],
  ['duplicate-tool-results', 'abilities'],
  ['lifetime-budget-retention', 'abilities'],
]);

/**
 * The new route for `url`'s old query, or null when it carries none: `{hash, sessionId}`.
 * Only known values map; anything else falls back to the shell's default page.
 */
export function legacyRoute(url) {
  const params = new URL(url).searchParams;
  const tab = params.get('tab');
  const sessionId = params.get('session_id') || '';
  const invite = params.get('chat_invite') || '';
  if (!tab && !sessionId && !invite) return null;
  // An invitation has its own page (shell/join-link.js takes the token from there).
  if (invite) return { hash: '#/join/' + encodeURIComponent(invite), sessionId: '' };
  let route = '';
  if (tab === 'app') {
    const view = params.get('appView') || 'dashboard';
    route = '/admin/' + (APP_VIEWS[view] || view);
  } else if (tab === 'agents') {
    const scope = params.get('agentScope');
    // A former Identity section opens the page that holds it now.
    const moved = params.get('agentView') === 'identity' && IDENTITY_MOVED.get(params.get('identitySection'));
    const view = moved || params.get('agentView') || 'config';
    const agent = params.get('agent') || '';
    if (scope === 'sessions' || scope === 'all' || view === 'sessions') route = '/sessions';
    else if (scope === 'create' || view === 'create') route = '/agents/new';
    else if (agent) {
      const page = Object.hasOwn(AGENT_VIEWS, view) ? AGENT_VIEWS[view] : view;
      route = `/agents/${encodeURIComponent(agent)}` + (page ? '/' + page : '');
    } else route = '/sessions';
  } else if (TABS[tab]) {
    route = TABS[tab];
  }
  return { hash: route ? '#' + route : '', sessionId: /^[A-Za-z0-9-]{1,64}$/.test(sessionId) ? sessionId : '' };
}

/**
 * The page a fresh load shows, from its old-style query (`legacy`, from legacyRoute), its hash
 * and whether the screen is narrow (the phone layout). `?session_id=` is the one carrier of the
 * open chat at every width: a page named by the link wins; otherwise a phone with a session id
 * opens its chat page (#/chat) rather than the list, and a desktop, whose chat is the column
 * beside the list, shows the list for #/chat instead of drawing the same chat twice.
 */
export function startHash({ legacy = null, hash = '', narrow = false } = {}) {
  if (legacy?.hash) return legacy.hash;
  const chatPage = /^#\/chat(\/|$)/.test(hash);
  if (!narrow && chatPage) return '#/sessions';
  if (narrow && legacy?.sessionId && (!hash || hash === '#')) return '#/chat';
  return hash && hash !== '#' ? hash : '#/sessions';
}
