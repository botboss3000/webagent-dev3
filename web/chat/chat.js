// Mounts the chat shell partial into a host element, then its own header, transcript and composer.
// Behaviour only: the markup is chat.html, the frame styles are chat.css.

import { WEB_ASSET_VERSION } from '../shell/version.js';
import { mountChatHeader } from './header/header.js';
import { mountComposer } from './composer/composer.js';
import { mountMessages } from './messages/messages.js';
import { connectSession } from './session/session.js';
import { api } from '../shell/api.js';
import { isLive, setFlagCatalog } from './controls/session-dropdown/row.js';
import { bindSessionMenu, mutateSession, renameInline } from '../components/session-menu/session-menu.js';

const PARTIAL = new URL(`./chat.html?v=${WEB_ASSET_VERSION}`, import.meta.url);
const SHELL_CONFIG = '/config/web/chat/chat-shell.json';

let shellConfig;

async function loadShellConfig() {
  if (shellConfig !== undefined) return shellConfig;
  shellConfig = null;
  try {
    const response = await fetch(SHELL_CONFIG, { headers: { accept: 'application/json' } });
    if (response.ok) shellConfig = await response.json();
  } catch {
    // Without the config each mount keeps the profile it declared.
  }
  return shellConfig;
}

// The mount declares its profile; narrow_follows_mobile decides whether a narrow window hands over.
async function resolveProfile(mount) {
  if (mount === 'mobile') return mount;
  const narrow = window.matchMedia('(max-width: 800px)').matches;
  if (!narrow) return mount;
  const config = await loadShellConfig();
  return config?.[mount]?.narrow_follows_mobile === true ? 'mobile' : mount;
}

/* The session an old /app link asked for (shell/legacy-url.js), taken once by the first chat:
   an invitation is redeemed into its session, a session id is opened. Null keeps Main Chat. */
async function requestedSession() {
  const invite = window.__webagentInvite;
  const id = window.__webagentOpenSession;
  window.__webagentInvite = window.__webagentOpenSession = null;
  try {
    if (invite) {
      const redeemed = await api('/chat-invitations/redeem', 'POST', { token: invite, client_request_id: crypto.randomUUID() });
      return { id: redeemed.session_id };
    }
    if (id) {
      const data = await api('/sessions/' + encodeURIComponent(id));
      return { ...(data.session || {}), id };
    }
  } catch (error) {
    console.warn('chat: the linked session could not open', error);
  }
  return null;
}

/**
 * `transport` is for a host without the browser's sign-in cookie (the embed widget): its
 * `request`, `createStream`, `me` and `resolveAsset` replace the cookie ones, `onLogin` answers
 * a typed /login, and `connect: false` waits for host.attachChat(row) instead of opening the
 * Main Chat at once.
 */
export async function mountChat(host, mount = 'desktop', agent = '', transport = null, opening = null) {
  if (!host) return host;
  const profile = await resolveProfile(mount);
  // A host keeps the identity it was filled for, so a different agent or profile replaces it.
  const identity = `${profile}|${agent}`;
  if (host.dataset.chatMount === identity) return host;
  const response = await fetch(PARTIAL, { headers: { accept: 'text/html' } });
  if (!response.ok) throw new Error(`chat shell ${response.status}`);
  host.disconnectChat?.();
  host.querySelector('#chat-messages')?.disposeScroll?.();
  host.replaceChildren();
  host.innerHTML = await response.text();
  host.dataset.mounted = 'yes';
  host.dataset.profile = profile;
  host.dataset.chatMount = identity;
  host.dataset.chatAgent = agent;
  // Width caps per profile (chat-shell.json widths): transcript column, header and composer.
  const config = await loadShellConfig();
  const widths = { ...config?.common?.widths, ...config?.[profile]?.widths };
  for (const [key, name] of [['content_max_width', '--chat-content-max-width'],
    ['header_max_width', '--chat-header-max-width'], ['footer_max_width', '--chat-footer-max-width']]) {
    if (typeof widths[key] === 'string' && CSS.supports('max-width', widths[key])) host.style.setProperty(name, widths[key]);
    else host.style.removeProperty(name);
  }
  await mountChatHeader(host.querySelector('.chat-panel-head'));
  await mountMessages(host.querySelector('#chat-messages'), host.dataset.profile);
  await mountComposer(host.querySelector('#composer'));
  // The surface draws first; the session attaches when it answers: the agent's Main Chat, until
  // the session shelf chooses another.
  const agentId = agent || 'shared_default';
  const attach = (chosen) => {
    host.disconnectChat?.();
    host.disconnectChat = null;
    return connectSession(host, agentId, chosen, transport || {})
      .then((disconnect) => { host.disconnectChat = disconnect; })
      .catch((error) => {
        console.warn('chat: session unavailable', error);
        host.querySelector('#chat-messages')?.showStatus?.(`This session could not open: ${error?.message || error}`);
      });
  };
  host.attachChat = attach;
  // A remount for another agent replaces the previous mount's listeners.
  host.chatEvents?.abort();
  host.chatEvents = new AbortController();
  const { signal } = host.chatEvents;
  // The header title draws the open session as the session list does: its list row on attach
  // and whenever a run starts or settles (a new flag and notification), the live run between.
  let row = null;
  let live = false;
  const showRow = () => host.querySelector('.chat-session-title')?.showSession?.(row);
  const fetchRow = (id) => (transport?.request || api)('/sessions?status=active').then((listing) => {
    setFlagCatalog(listing.flags);
    const found = (listing.sessions || []).find((item) => item.id === id);
    if (found && host.dataset.session === id) { row = found; showRow(); }
  }).catch(() => {});
  host.addEventListener('chat:session', (event) => {
    const { session } = event.detail;
    row = session;
    live = false;
    showRow();
    void fetchRow(session.id);
  }, { signal });
  // Right-click or long-press on the title: the session list's options for the open session.
  const request = transport?.request || api;
  const mutate = async (item, action, fields = {}) => {
    await mutateSession(request, item, action, fields);
    await fetchRow(item.id);
  };
  const failed = (error) => host.querySelector('#chat-messages')?.dispatchEvent(new CustomEvent('chat:note', { bubbles: true, detail: { message: error.message } }));
  bindSessionMenu(host.querySelector('.chat-panel-head'), {
    rowSelector: '.chat-session-title',
    itemFor: () => row?.id && row,
    actionsFor: (item, title) => ({
      pin: () => mutate(item, 'patch', { pinned: !item.pinned }),
      rename: () => {
        const label = title.querySelector('.session-row-title-label');
        if (label) renameInline(label, item, (text) => void mutate(item, 'patch', { title: text }).catch(failed));
      },
      refresh: () => fetchRow(item.id),
      flag: (changes) => mutate(item, 'patch', changes),
      archive: () => mutate(item, 'archive'),
    }),
    onError: failed,
    signal,
  });
  host.addEventListener('chat:runs', ({ detail }) => {
    if (!row) return;
    const active = detail.runs.find((run) => isLive({ run_status: run.status }));
    const status = active?.status || detail.runs[0]?.status;
    if (status) row = { ...row, run_status: status, run_started_at: active ? active.created_at || row.run_started_at : null };
    showRow();
    if (!!active !== live) { live = !!active; void fetchRow(row.id); }
  }, { signal });
  host.addEventListener('chat:session-shelf', (event) => {
    void import('./session/shelf.js').then(({ openShelf }) => openShelf({
      agentId,
      current: host.dataset.session,
      trigger: event.target,
      actions: host.shareControls,
      request: transport?.request,
      // The app lists the account's agents; a widget stays bound to the agent it was installed for.
      agents: transport ? null : () => request('/models/agents'),
      startAgent: transport ? null : async (chosen, item) => {
        if (chosen === agentId) { if (item.id !== host.dataset.session) await attach(item); return; }
        await mountChat(host, mount, chosen, transport, item);
      },
      select: (item) => { if (item.id !== host.dataset.session) attach(item); },
    }));
  }, { signal });
  // The More button: the open session's details (session/details.js), kept by session.js.
  host.addEventListener('chat:details-shelf', (event) => {
    void import('./session/details.js').then(({ openDetails }) => openDetails({ details: host.chatDetails, trigger: event.target }));
  }, { signal });
  if (opening) void attach(opening);
  else if (transport?.connect !== false) void requestedSession().then(attach);
  return host;
}
