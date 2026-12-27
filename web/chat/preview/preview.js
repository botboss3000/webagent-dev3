// The chat configurator's mock chat: the real chat panel (the desktop column, or the phone's
// chat page) mounted on the fixed sample conversation (sample.js) with the configurator's draft
// look. A fake transport answers every request from the sample, so nothing reaches a session and
// every button works with nothing behind it. Leaving the configurator page, or opening a real
// session, puts the panel back on the conversation it showed before.

import { seedChatConfig } from '../../components/chat-config/chat-config.js';
import { PREVIEW_SESSION, PREVIEW_USER, sampleSnapshot } from './sample.js';

// The agent key the draft documents are seeded under, so the real agent's held files stay as saved.
const previewAgent = (agentId) => 'preview~' + agentId;
const CSS = new URL('./preview.css', import.meta.url).href;

let state = null; // {host, mount, agentId, meta, docs, panel, restore: {agent, session}, route}

const phone = () => window.matchMedia('(max-width: 800px)').matches;
/** The chat host the preview takes over: the phone chat page, else the desktop column. */
function chatHost() {
  if (phone()) return { host: document.querySelector('.chat-page'), mount: 'mobile' };
  return { host: document.getElementById('chat-panel'), mount: 'desktop' };
}

function transport(agentId, meta, panel = () => '') {
  const me = { user_id: PREVIEW_USER, user: 'preview', is_admin: false };
  return {
    me,
    async request(path, method = 'GET') {
      const url = String(path);
      if (url.startsWith('/sessions/' + PREVIEW_SESSION) && method === 'GET') {
        if (url.includes('/runs/') && url.includes('/logs')) return { events: [], cursor: 0, has_more: false };
        if (url.includes('/administrator/notices')) return { notices: [] };
        if (url.includes('/tree')) return { sessions: [] };
        if (url.includes('?') || url === '/sessions/' + PREVIEW_SESSION) return sampleSnapshot(panel(), previewAgent(agentId));
        return {};
      }
      // Nothing is ever sent: a send shows the chat's own "Message not sent" panel.
      if (method === 'POST' && /\/messages$/.test(url)) throw Object.assign(new Error('This is the message-not-sent panel: the sample chat sends nothing.'), { status: 503 });
      if (url === '/models/agents') return { agents: [{ id: previewAgent(agentId), name: meta?.name || 'Agent', avatar_color: meta?.avatar_color || '', avatar_image: meta?.avatar_image || '' }] };
      if (url.includes('/allowance')) return { limits: [] };
      return {};
    },
    createStream: () => ({ onmessage: null, onerror: null, onopen: null, addEventListener() {}, close() {} }),
    // The sample's attachment has no file behind it.
    resolveAsset: () => '',
  };
}

function attachStyles() {
  if (!document.querySelector(`link[href="${CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: CSS }));
}

/** Mounts the real chat in `host` on the sample conversation, painted from `docs(profile)` (the
 *  draft's resolved chat files), with the Preview label unless `label` is false (the Chat designer,
 *  whose sample must show only the design). The widget preview uses it too. */
export async function mountSample(host, mount, { agentId, meta = null, docs, panel = () => '', label = true }) {
  const { mountChat } = await import('../chat.js');
  const agent = previewAgent(agentId);
  for (const profile of ['desktop', 'mobile', 'widget']) seedChatConfig({ agent, profile, docs: docs(profile) });
  host.dataset.chatPreview = '1';
  host.dataset.chatMount = '';
  attachStyles();
  await mountChat(host, mount, agent, transport(agentId, meta, panel),
    { id: PREVIEW_SESSION, agent_id: agent, title: 'Preview' }, meta);
  // The buttons a chat shows only once it is shared are part of the look, so the sample shows them.
  for (const button of host.querySelectorAll('.chat-panel-head [data-chat-control]')) button.showSharing?.({ share: true, people: true, unread: 0 });
  if (!label) return;
  const badge = Object.assign(document.createElement('span'), { className: 'chat-preview-badge', textContent: 'Preview' });
  badge.setAttribute('role', 'status');
  host.querySelector('.chat-panel-head')?.append(badge);
}

// The widget's sign-in card (chat/core/sign-in-panel.js): its buttons only close it here.
async function showSignIn(host, meta) {
  // After the sample session has attached and drawn its own panel, as for the send-error card.
  await host.chatAttaching?.catch(() => {});
  await new Promise((done) => setTimeout(done, 300));
  if (state?.panel !== 'signin') return;
  const { openWidgetSignIn } = await import('../core/sign-in-panel.js');
  openWidgetSignIn(host, { agent: meta?.name || 'this agent', message: 'This is the sign-in panel. The website widget shows it when a visitor must sign in to continue.',
    identity: '', signIn: () => {}, guest: () => {} });
}

async function draw() {
  const { host, mount, agentId, meta, docs } = state;
  await mountSample(host, mount, { agentId, meta, docs, panel: () => state?.panel || '' });
  if (state?.panel === 'signin') await showSignIn(host, meta);
  if (state?.panel === 'send-error') {
    // The sample draws the panel a refused send raises, into the chat's own action panel slot.
    // After the sample session has attached and drawn its own panels, which clear this slot.
    await host.chatAttaching?.catch(() => {});
    await new Promise((done) => setTimeout(done, 300));
    const slot = host.querySelector('#chat-action-panel');
    if (slot && state?.panel === 'send-error') {
      const { mountChatActionPanel } = await import('../core/chat-action-panel.js');
      const ui = mountChatActionPanel({ root: { querySelector: (selector) => (selector === '#chat-action-panel' ? slot : null) },
        guard: (fn) => fn, request: async () => ({}), note: () => {} });
      ui.showSendError({ message: 'This is the message-not-sent panel: the sample chat sends nothing.', retry: async () => {} });
    }
  }

  // Choosing a real session from the shelf or the session list ends the preview first.
  const open = host.openSession;
  host.openSession = async (item) => { await closePreview(); return host.openSession === open ? open(item) : host.openSession(item); };
}

/* The phone's chat page mounts its own chat when first shown: wait for that mount and its
   session attach to settle, so it cannot draw over the preview afterwards. */
async function settled(host) {
  for (let i = 0; i < 100 && !host.dataset.chatMount; i += 1) await new Promise((done) => setTimeout(done, 50));
  await host.chatAttaching?.catch(() => {});
}

// Leaving the configurator page (anywhere but the chat itself) ends the preview.
window.addEventListener('hashchange', () => setTimeout(() => {
  if (!state || location.hash.startsWith('#/chat')) return;
  // Back on the configurator's own address (the phone's Back to settings) keeps it; the page may
  // not be drawn yet when this runs, so the address decides.
  let home = '';
  try { home = new URL(state.route, location.href).hash; } catch {}
  if (location.hash === home && new URLSearchParams(location.search).get('identitySection') === 'chat-configurator') return;
  if (!document.querySelector('[data-chat-configurator]')?.getClientRects().length) void closePreview();
}, 0));

/** Whether the mock chat is showing. */
export const previewOpen = () => Boolean(state);
/** The configurator page that opened the preview (its address), for Back to settings. */
export const previewRoute = () => state?.route || '';

/**
 * Shows the sample in the chat panel. `docs(profile)` returns the draft's resolved chat files
 * (file name → document); `meta` is the agent's name and colour for the header.
 */
export async function openPreview({ agentId, meta = null, docs, route = location.hash }) {
  // The phone's chat page appears once the route switch draws it.
  let found = chatHost();
  for (let i = 0; i < 100 && !found.host; i += 1) { await new Promise((done) => setTimeout(done, 50)); found = chatHost(); }
  const { host, mount } = found;
  if (!host) return false;
  await settled(host);
  if (!state || state.host !== host) {
    if (state) await closePreview();
    state = { host, mount, agentId, meta, docs, panel: '', route,
      restore: { agent: host.dataset.chatPreview ? '' : host.dataset.chatAgent || '', session: host.dataset.session || '' } };
  } else Object.assign(state, { agentId, meta, docs, route });
  await draw();
  return true;
}

/** Redraws the open preview with new draft documents (a configurator edit). */
export async function updatePreview(docs) {
  if (!state) return;
  state.docs = docs;
  await draw();
}

/** Shows one of sample.js's PANELS (or none) in the open preview. */
export async function showPanel(panel) {
  if (!state) return;
  state.panel = panel;
  await draw();
}
export const shownPanel = () => state?.panel || '';

/** Puts the chat panel back on the conversation it showed before the preview. */
export async function closePreview() {
  if (!state) return;
  const { host, mount, restore } = state;
  state = null;
  delete host.dataset.chatPreview;
  host.dataset.chatMount = '';
  const { mountChat } = await import('../chat.js');
  await mountChat(host, mount, restore.agent, null, restore.session ? { id: restore.session } : null, null, !restore.session);
}
