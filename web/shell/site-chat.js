// The app's own site chat (docs/widget-triggers.md, "In the app"): the default agent's chat widget
// in a floating window by the corner, separate from the chat column, as a helper while the user
// finds their way around. It is the website widget's launcher and window (chat/widget/window.js)
// with the signed-in chat mounted in place (no iframe, so it runs as the user, not a guest), and
// the same page triggers: the agent's embed descriptor gives the look and the trigger rules, and it
// shows only while the agent's widget allows this site's origin (Identity > Embedded chat widget).
// Its open session is remembered per browser; the column keeps the address bar and the session
// it restores.

import { api } from './api.js';
import { isLightTheme, themed } from '../components/chat-config/chat-config.js';
import { createSuggestionStore } from '../embed/triggers.js';
import { PAGE_EVENT } from '../chat/messages/row-kinds.js';

const DEFAULT_AGENT = 'shared_default';
// The open widget of each agent, so the sidebar reuses one instead of stacking a second.
const widgets = new Map();
const WINDOW_CSS = new URL('../chat/widget/window.css', import.meta.url).href;
// Run states that still hold the chat (as the website widget counts them, embed/embed-app.js).
const ACTIVE = ['queued', 'running', 'waiting_approval', 'waiting_gate', 'waiting_external'];

/** Opens `agent`'s own corner widget on `session` (a new chat from the sidebar), mounting it with a
    top-right close button when it is not open yet. */
export async function openAgentWidget(agent, session) {
  const open = widgets.get(agent) || await mountSiteChat(agent, { closable: true });
  if (!open) throw Error('This agent\'s chat widget is not available');
  await open.open(session);
}

/** Mounts `agent`'s corner chat when its widget allows this origin (the app's own site always is);
    quietly does nothing otherwise. A closable widget has an × in its launcher's top-right corner. */
export async function mountSiteChat(agent = DEFAULT_AGENT, { closable = false } = {}) {
  const AGENT = agent;
  // The default agent keeps its original keys; other agents' widgets keep theirs apart.
  const keyed = (name) => `webagent.site-chat.${name}` + (agent === DEFAULT_AGENT ? '' : `:${agent}`);
  const SESSION_KEY = keyed('session');
  const remembered = () => { try { return localStorage.getItem(SESSION_KEY) || ''; } catch { return ''; } };
  const remember = (id) => { try { if (id) localStorage.setItem(SESSION_KEY, id); else localStorage.removeItem(SESSION_KEY); } catch { /* not kept */ } };
  let descriptor;
  try {
    const response = await fetch(`/api/v3/embed/${encodeURIComponent(AGENT)}/descriptor?origin=${encodeURIComponent(location.origin)}`, { credentials: 'omit' });
    if (!response.ok) return null;
    descriptor = await response.json();
  } catch { return null; }
  if (widgets.has(agent)) return widgets.get(agent);
  const { createFloatingChat, createChatLauncher, createLauncherBubbles, themedProfile, watchPage } = await import('../chat/widget/window.js');
  if (!document.querySelector(`link[href="${WINDOW_CSS}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: WINDOW_CSS }));
  const light = () => document.body.classList.contains('light-mode');
  const withClose = (profile) => {
    if (!closable) return profile;
    const launcher = profile.launcher || {};
    const corners = { ...(launcher.corner_buttons || {}), enabled: true,
      top_right: { type: 'close_all', icon: 'x', tooltip: 'Close this widget', enabled: true } };
    return { ...profile, launcher: { ...launcher, corner_buttons: corners } };
  };
  const profileFor = () => withClose(themedProfile(descriptor.widget || {}, light()));
  const panel = Object.assign(document.createElement('div'), { className: 'site-chat-panel' });
  panel.dataset.chatSecondary = 'true';
  panel.dataset.chatLockAgent = 'true';
  document.body.append(panel);
  // chat-widget.json window.theme forces light or dark on the window and the chat inside it (null
  // follows the page); window.background recolours its base, as the website widget does
  // (embed/embed-app.js). Applied to the panel, and to the window around it once it exists.
  const TONES = { page: '--bg-0', elev: '--bg-elev', tint: '--bg-tint', tint_2: '--bg-tint-2', tint_strong: '--bg-tint-strong', accent: '--accent', accent_soft: '--accent-soft', danger: '--danger' };
  const windowStyle = descriptor.widget?.window || {};
  const applyWindowLook = () => {
    const forced = ['light', 'dark'].includes(windowStyle.theme) ? windowStyle.theme : null;
    for (const element of new Set([panel, panel.closest('.wa-chat-window')].filter(Boolean))) {
      if (forced) element.dataset.themeMode = forced; else delete element.dataset.themeMode;
      const chosen = themed(windowStyle.background, isLightTheme(element));
      const background = typeof chosen === 'string' ? chosen.trim() : '';
      // A tone is read as its colour first: --bg-0 naming a token computed from --bg-0 would be a cycle.
      element.style.removeProperty('--bg-0');
      const value = TONES[background] ? getComputedStyle(element).getPropertyValue(TONES[background]).trim()
        : (background && CSS.supports('color', background) ? background : '');
      if (value) { element.dataset.palette = ''; element.style.setProperty('--bg-0', value); }
      else delete element.dataset.palette;
    }
  };
  applyWindowLook();

  let mounted = null;
  // The chat itself mounts the first time the window opens: a closed launcher costs no stream.
  const ensureChat = () => (mounted ||= (async () => {
    const { mountChat } = await import('../chat/chat.js');
    const id = remembered();
    let opening = null;
    if (id) {
      const data = await api('/sessions/' + encodeURIComponent(id) + '?view=summary').catch(() => null);
      const row = data?.session;
      if (row?.agent_id === AGENT) opening = { ...row, id };
      else remember('');
    }
    panel.addEventListener('chat:session', (event) => remember(event.detail?.session?.id || ''));
    panel.addEventListener('chat:runs', (event) => { runs = event.detail?.runs || []; void drainAutoRuns(); });
    await mountChat(panel, 'widget', AGENT, null, opening, null, true);
  })());

  let open = false;
  const show = async () => {
    shell.open(); launcher.hide(); open = true;
    applyWindowLook();
    bubbles.clearAttention();
    await ensureChat();
  };
  // On desktop a sidebar widget first opens at the bottom right of the main content, clear of the sidebar.
  if (closable && !matchMedia('(max-width: 800px)').matches) {
    try {
      const main = document.querySelector('#main-panel')?.getBoundingClientRect();
      if (main?.width && !localStorage.getItem(keyed('geometry'))) {
        localStorage.setItem(keyed('geometry'), JSON.stringify({ x: main.right - 440 - 20, y: main.bottom - 620 - 20 }));
      }
    } catch { /* default corner */ }
  }
  const shell = createFloatingChat({
    panel, profile: profileFor(), embedded: true, storageKey: keyed('geometry'),
    onMinimize: () => { open = false; launcher.show('minimized'); },
    onClose: () => { open = false; launcher.show('closed'); },
  });
  const launcher = createChatLauncher({
    profile: profileFor(), storageKey: keyed('draft'),
    onOpen: () => void show(),
    onAction: async (type) => {
      if (type === 'close_all' && closable) { remove(); return; }
      if (type === 'close_all') { shell.close(); return; }
      await show();
      if (type === 'sessions') panel.querySelector('.chat-panel-head')?.dispatchEvent(new CustomEvent('chat:session-shelf', { bubbles: true }));
    },
    onSend: async (text) => { await show(); await send(text); },
  });
  // Each further widget's launcher sits to the left of the ones already open.
  launcher.element.style.marginRight = `${widgets.size * 72}px`;
  launcher.element.dataset.agent = agent;
  document.body.append(launcher.element);
  const themeWatch = new MutationObserver(() => { const next = profileFor(); shell.setProfile(next); launcher.setProfile(next); applyWindowLook(); });
  themeWatch.observe(document.body, { attributes: true, attributeFilter: ['class'] });

  /** Types `text` into the corner chat and sends it, as the user would. */
  async function send(text) {
    await ensureChat();
    const field = panel.querySelector('.composer-input');
    if (!field) throw Error('The chat is not ready yet');
    field.value = text;
    field.dispatchEvent(new Event('input', { bubbles: true }));
    if (panel.chatControl) await panel.chatControl.send();
    else panel.querySelector('.composer-btn-send')?.click();
  }

  // Page triggers: suggestions wait by the launcher until tapped; auto-run rules send a Page event
  // into the corner chat's session once it has no run going (a first visit has no session yet, so
  // those wait as suggestions instead).
  const rules = Array.isArray(descriptor.triggers?.rules) ? descriptor.triggers.rules : [];
  const suggestions = createSuggestionStore(`app:${AGENT}`);
  const pendingRuns = new Map();
  let runs = [];
  let draining = false;
  const bubbles = createLauncherBubbles(launcher, {
    onUse: async (item) => {
      await show();
      await send(item.text);
      suggestions.take(item.id);
      paint();
    },
    onDismiss: (item) => { suggestions.take(item.id); paint(); },
    onNote: () => void show(),
  });
  const paint = () => bubbles.setItems(open ? [] : suggestions.list().slice(0, 3));
  async function drainAutoRuns() {
    const session = panel.dataset.session;
    if (draining || !pendingRuns.size || !session) return;
    if (runs.some((run) => ACTIVE.includes(run.status))) return;
    draining = true;
    try {
      const [id, item] = pendingRuns.entries().next().value;
      pendingRuns.delete(id);
      const data = Object.keys(item.data || {}).length ? '\n\n[Untrusted page data]\n' + JSON.stringify(item.data) : '';
      await api('/sessions/' + encodeURIComponent(session) + '/messages', 'POST',
        { text: PAGE_EVENT + item.text + data, attachment_ids: [], client_message_id: crypto.randomUUID() });
    } catch (error) {
      console.warn('site chat: page event not sent', error);
    } finally {
      draining = false;
    }
  }
  watchPage({
    rules,
    exclude: { contains: (node) => panel.contains(node) || launcher.element.contains(node) || node.closest?.('.wa-chat-window') },
    onEvent: (event, data) => {
      const made = suggestions.fire(rules, event, data);
      const session = remembered();
      for (const item of made) if (item.mode === 'auto_run' && session) { suggestions.take(item.id); pendingRuns.set(item.id, item); }
      paint();
      if (pendingRuns.size) void ensureChat().then(drainAutoRuns);
    },
  });
  // A run that ends while the window is closed rings the launcher with its flag and note.
  let wasLive = false;
  panel.addEventListener('chat:runs', (event) => {
    const live = (event.detail?.runs || []).some((run) => ACTIVE.includes(run.status));
    if (wasLive && !live && !open && panel.dataset.session) {
      void api('/sessions/' + encodeURIComponent(panel.dataset.session) + '?view=summary').then((data) => {
        const row = data?.session || {};
        if (row.flag && !open) bubbles.setAttention({ flag: String(row.flag), note: typeof row.notification === 'string' ? row.notification : '', session_id: row.id });
      }).catch(() => {});
    }
    wasLive = live;
  });
  launcher.show('closed');
  paint();

  // Removes this widget's launcher, window and chat; the sidebar can open it again.
  function remove() {
    themeWatch.disconnect();
    launcher.destroy();
    shell.destroy();
    panel.remove();
    widgets.delete(agent);
  }
  const handle = {
    remove,
    /** Shows the window, on `session` when given (a new chat). */
    async open(session) {
      if (session?.id) {
        remember(session.id);
        if (mounted) { await mounted; await panel.openSession?.(session); }
      }
      await show();
    },
  };
  widgets.set(agent, handle);
  return handle;
}
