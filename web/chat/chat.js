// Mounts the chat shell partial into a host element, then its own header, transcript and composer.
// Behaviour only: the markup is chat.html, the frame styles are chat.css.

import { showSession } from './session/address.js';
import { applyChatLook } from '../components/appearance/chat-look.js';
import { WEB_ASSET_VERSION } from '../shell/version.js';
import { leaveChat } from './sharing/leave-chat.js';
import { mountChatHeader } from './header/header.js';
import { mountComposer } from './composer/composer.js';
import { mountMessages } from './messages/messages.js';
import { connectSession } from './session/session.js';
import { api } from '../shell/api.js';
import { readMode } from './session/sections.js';
import { isLive, setFlagCatalog } from './controls/session-dropdown/row.js';
import { bindSessionMenu, mutateSession, renameInline } from '../components/session-menu/session-menu.js';
import { windowMenuRows } from './controls/window/window.js';
import { paintFrame } from '../components/appearance/appearance.js';
import { AGENT_FILES, SHARED_FILES, agentStylesOf, isLightTheme, loadChatConfig, refreshChatConfig } from '../components/chat-config/chat-config.js';
import { lookAction } from './core/look-update.js';
import { fontStack } from '../components/appearance/fonts.js';
import { brand } from '../shared-assets/brand/brand.js';

const TONES = { page:'--bg-0', elev:'--bg-elev', tint:'--bg-tint', tint_2:'--bg-tint-2', tint_strong:'--bg-tint-strong', accent:'--accent', accent_soft:'--accent-soft', danger:'--danger' };

function luminanceOfHex(hex) {
  try {
    const c = hex.trim();
    let r,g,b;
    if (/^#([0-9a-f]{3})$/i.test(c)) { r=parseInt(c[1]+c[1],16); g=parseInt(c[2]+c[2],16); b=parseInt(c[3]+c[3],16); }
    else if (/^#([0-9a-f]{6})$/i.test(c)) { r=parseInt(c.slice(1,3),16); g=parseInt(c.slice(3,5),16); b=parseInt(c.slice(5,7),16); }
    else return null;
    const ch = (v) => { const x=v/255; return x<=0.03928? x/12.92 : Math.pow((x+0.055)/1.055,2.4); };
    return 0.2126*ch(r)+0.7152*ch(g)+0.0722*ch(b);
  } catch { return null; }
}

function resolveThemeColour(value, dark) {
  if (value === null || value === undefined) return null;
  if (typeof value === 'string') {
    if (TONES[value]) return null; // tone: leave as token? handle separately
    // named colour? try as css colour
    return value;
  }
  if (value && typeof value === 'object') {
    return dark ? value.dark : value.light;
  }
  return null;
}

function applyChatTheme(host, theme) {
  if (!host) return;
  const t = theme || {};
  // remove previous
  const props = ['--bg-0','--fg-1','--brand','--palette-lift','--palette-tint','--palette-border','--palette-muted','--font-sans','--font-mono','--font-scale'];
  // determine dark mode
  const dark = !isLightTheme(host);
  const colour = t.colour;
  let bg0 = null;
  let isTone = false;
  if (colour !== null && colour !== undefined) {
    if (typeof colour === 'string') {
      if (TONES[colour]) { isTone = true; bg0 = null; }
      else { bg0 = colour; }
    } else if (colour && typeof colour === 'object') {
      bg0 = dark ? colour.dark : colour.light;
    }
  }
  if (bg0 === null && !isTone && (colour === null || colour === undefined)) {
    // no theme colour: remove scope
    host.removeAttribute('data-palette');
    for (const p of props) host.style.removeProperty(p);
    // font still may apply? If colour null but font set, apply font only without palette
  }
  // Apply palette if colour present
  const hasColour = (colour !== null && colour !== undefined);
  if (hasColour) {
    host.setAttribute('data-palette', '');
    if (isTone) {
      // map tone to outer token
      host.style.setProperty('--bg-0', `var(${TONES[colour]})`);
    } else if (bg0) {
      host.style.setProperty('--bg-0', bg0);
    }
    // ink
    let ink = t.ink;
    if (ink === null || ink === undefined || ink === 'auto' || ink === 'inherit') {
      const lum = bg0 ? luminanceOfHex(bg0) : null;
      const auto = (lum === null) ? (dark ? '#ffffff' : '#000000') : (lum < 0.5 ? '#ffffff' : '#000000');
      // only set if auto/inherit/null; if inherit leave unset
      if (ink === null || ink === undefined || ink === 'auto') host.style.setProperty('--fg-1', auto);
      else host.style.removeProperty('--fg-1');
    } else if (ink === 'theme') {
      host.style.setProperty('--fg-1', dark ? '#ffffff' : '#000000');
    } else {
      const v = (typeof ink === 'object') ? (dark ? ink.dark : ink.light) : ink;
      if (v) host.style.setProperty('--fg-1', v);
    }
    // brand
    let brand = t.brand;
    if (brand === null || brand === undefined) {
      // derive from ink
      const inkVal = host.style.getPropertyValue('--fg-1').trim() || (dark ? '#ffffff' : '#000000');
      host.style.setProperty('--brand', inkVal);
    } else {
      const v = (typeof brand === 'object') ? (dark ? brand.dark : brand.light) : brand;
      if (v) host.style.setProperty('--brand', v);
    }
    // strength
    const st = t.strength || {};
    const map = { lift:'--palette-lift', tint:'--palette-tint', border:'--palette-border', muted:'--palette-muted' };
    for (const [k, css] of Object.entries(map)) {
      const v = st[k];
      if (typeof v === 'number') host.style.setProperty(css, v + '%');
      else host.style.removeProperty(css);
    }
  } else {
    // no colour: still maybe remove palette; but if font only, keep font
    // Remove palette props that were set
    if (!hasColour) {
      // keep data-palette? remove
      host.removeAttribute('data-palette');
      host.style.removeProperty('--bg-0');
      host.style.removeProperty('--fg-1');
      host.style.removeProperty('--brand');
      for (const css of ['--palette-lift','--palette-tint','--palette-border','--palette-muted']) host.style.removeProperty(css);
    }
  }
  host._chatTheme = t;
  const portal = host.dataset.chatSecondary ? null : document.getElementById('app-notifications');
  if (portal) {
    if (hasColour) {
      portal.setAttribute('data-palette', '');
      for (const p of props) { const v = host.style.getPropertyValue(p); if (v) portal.style.setProperty(p, v); else portal.style.removeProperty(p); }
    } else {
      portal.removeAttribute('data-palette');
      for (const p of props) portal.style.removeProperty(p);
    }
  }
  // font
  const f = t.font || {};
  if (f.family && fontStack(f.family)) host.style.setProperty('--font-sans', fontStack(f.family));
  else host.style.removeProperty('--font-sans');
  if (f.mono && fontStack(f.mono)) host.style.setProperty('--font-mono', fontStack(f.mono));
  else host.style.removeProperty('--font-mono');
  if (typeof f.scale === 'number') host.style.setProperty('--font-scale', String(f.scale));
  else host.style.removeProperty('--font-scale');
  // reapply on theme toggle
}

const PARTIAL = new URL(`./chat.html?v=${WEB_ASSET_VERSION}`, import.meta.url);
// The agent whose look the default (agent-less) mount shows.
const DEFAULT_AGENT = 'shared_default';

// The mount declares its profile; narrow_follows_mobile decides whether a narrow window hands over.
// It is not an agent-overridable key, so it is read from the memory held for this mount.
async function resolveProfile(mount, agent) {
  if (mount === 'mobile') return mount;
  const narrow = window.matchMedia('(max-width: 800px)').matches;
  if (!narrow) return mount;
  const config = await loadChatConfig('chat-shell.json', { agent, profile: mount });
  return config.narrow_follows_mobile === true ? 'mobile' : mount;
}

/** The roster's stored name, description and avatar for one agent, or null when unavailable. */
async function agentIdentity(request, agent) {
  try {
    const body = await request('/models/agents');
    const found = (Array.isArray(body) ? body : body.agents || []).find((item) => item.id === agent);
    if (found) return { name: found.name || agent, description: found.description || '', avatar_color: found.avatar_color || '', avatar_image: found.avatar_image || '' };
  } catch {
    // Signed out, the roster is refused: the agent that greets visitors goes by the app's name, as in the sidebar.
    if (window.__webagentSignedOut?.agent === agent) return { name: brand.name };
  }
  return null;
}

/** Shows that the chat could not load, with a button that runs `retry`, in place of what `host` held. */
function showUnavailable(host, retry) {
  host.disconnectChat?.();
  host.disconnectChat = null;
  host.dataset.chatMount = '';
  const box = document.createElement('div');
  box.className = 'chat-unavailable';
  box.setAttribute('role', 'alert');
  const again = Object.assign(document.createElement('button'), { type: 'button', className: 'btn btn-sm', textContent: 'Try again' });
  again.addEventListener('click', () => { again.disabled = true; retry(); });
  box.append(Object.assign(document.createElement('p'), { textContent: 'The chat could not load.' }), again);
  host.replaceChildren(box);
}

/* Revalidates the mount's files with the server (an unchanged file is a 304): the four an agent may
   restyle for this agent, the two that are the app's alone for every agent. True when any changed. */
async function refreshMount(agent, profile) {
  const changed = await Promise.all([
    refreshChatConfig({ agent, profile, files: AGENT_FILES }),
    refreshChatConfig({ profile, files: SHARED_FILES }),
  ]);
  return changed.some(Boolean);
}

/* The flags' labels and colours (config/engine/gates/closing_status.json), read once per page
   for the chat headers: a one-row statistics page carries them, so no header reads the whole
   session list. A caller without that route (the widget's credential) reads the list once. */
let flagCatalog = null;
function loadFlagCatalog(request) {
  flagCatalog ||= request('/sessions/stats?status=active&limit=1&offset=0')
    .catch(() => request('/sessions?status=active'))
    .then((page) => setFlagCatalog(page.flags))
    .catch(() => { flagCatalog = null; });
  return flagCatalog;
}

/* The session an app load opens: the one an old /app link asked for (shell/legacy-url.js), taken
   once by the first chat,
   else, when `newest` is set, the caller's most recently active session of any agent, or of `only`
   (the agent a shared link names); a pin or Main Chat gives no priority. Null opens no session: the
   first send creates one. */
async function requestedSession(newest = false, only = '') {
  const id = window.__webagentOpenSession;
  window.__webagentOpenSession = null;
  try {
    if (id) {
      // Only the row (title, agent): the history is read once, when the chat attaches.
      const data = await api('/sessions/' + encodeURIComponent(id) + '?view=summary').catch((error) => {
        // A deleted chat, or another account's: say so, or offer staff to join, rather than open the newest one.
        if (error.status === 403 || error.status === 404) return null;
        throw error;
      });
      return data ? { ...(data.session || {}), id } : { unavailable: true, id };
    }
  } catch (error) {
    console.warn('chat: the linked session could not open', error);
  }
  if (!newest) return null;
  try {
    const listing = await api('/sessions?status=active');
    const sessions = (Array.isArray(listing) ? listing : listing.sessions || []).filter((item) => !only || item.agent_id === only);
    return sessions.reduce((best, item) => ((item.last_active_at || 0) > (best?.last_active_at || 0) ? item : best), null);
  } catch (error) {
    console.warn('chat: the session list could not be read', error);
    return null;
  }
}

/**
 * A second chat on the same page (the app's corner chat, shell/site-chat.js) marks its host
 * data-chat-secondary: it leaves the address bar, the chat toggle and the app's notification
 * colours to the column. data-chat-lock-agent keeps it on its own agent: its shelf offers only
 * that agent's sessions.
 *
 * `transport` is for a host without the browser's sign-in cookie (the embed widget): its
 * `request`, `createStream`, `me` and `resolveAsset` replace the cookie ones, `onLogin(command)` answers
 * a typed /login or /signup ('login' or 'signup'), `sharing: true` gives it Share, Request help and People, with
 * `afterLeave()` opening another chat once the person left this one, `keepCopy: false` leaves no copy of the chat in the browser, and `connect: false` waits for host.attachChat(row) instead of opening a
 * session at once.
 */
export async function mountChat(host, mount = 'desktop', agent = '', transport = null, opening = null, agentMeta = null, skipOpenSession = false) {
  if (!host) return host;
  const mountAgent = opening?.agent_id || agent || '';
  const configAgent = mountAgent || DEFAULT_AGENT;
  const profile = await resolveProfile(mount, configAgent);
  // A host keeps the identity it was filled for, so a different agent or profile replaces it.
  const identity = `${profile}|${mountAgent}`;
  if (host.dataset.chatMount === identity) return host;
  const swapped = Boolean(host.dataset.chatMount) && host.dataset.chatAgent !== mountAgent;
  // First paint is this agent's look: its resolved files are revalidated before anything is drawn.
  const partial = fetch(PARTIAL, { headers: { accept: 'text/html' } }).catch(() => null);
  await refreshMount(configAgent, profile);
  const response = await partial;
  if (!response?.ok) {
    // For example while the app restarts. A host page with its own sign-in sets the chat up itself, so it starts over.
    console.warn('chat: the page could not load, status', response?.status ?? 'none');
    showUnavailable(host, () => (transport ? window.location.reload()
      : void mountChat(host, mount, agent, transport, opening, agentMeta, skipOpenSession)));
    return host;
  }
  host.disconnectChat?.();
  host.querySelector('#chat-messages')?.disposeScroll?.();
  host.replaceChildren();
  // Nothing of the chat shows until its look, header, transcript, composer and agent are loaded:
  // an empty panel is better than the default composer flashing before the configured one.
  host.dataset.chatConfiguring = 'yes';
  host.style.visibility = 'hidden';
  host.innerHTML = await response.text();
  host.dataset.mounted = 'yes';
  host.dataset.profile = profile;
  host.dataset.chatMount = identity;
  host.dataset.chatAgent = mountAgent;
  // The frame paints from the shell's surface and surround blocks (the agent's own look included); width caps
  // per profile (chat-shell.json widths): transcript column, header and composer.
  const config = await loadChatConfig('chat-shell.json', { agent: configAgent, profile });
  // The controls this person's level has here, for the places with no list of their own
  // (chat/core/held.js); absent when the server did not say.
  host.chatHeld = Array.isArray(config.held) ? new Set(config.held) : null;
  await paintFrame(host, config, agentStylesOf(config));
  applyChatTheme(host, config.theme);
  applyChatLook(host, config.appearance, config.surface);
  if (!host._chatThemeObserver) {
    host._chatThemeObserver = new MutationObserver(() => { applyChatTheme(host, host._chatTheme); applyChatLook(host, host._chatLook); });
    host._chatThemeObserver.observe(document.body, { attributes: true, attributeFilter: ['class'] });
  }
  const widths = config.widths || {};
  for (const [key, name] of [['content_max_width', '--chat-content-max-width'],
    ['header_max_width', '--chat-header-max-width'], ['footer_max_width', '--chat-footer-max-width']]) {
    if (typeof widths[key] === 'string' && CSS.supports('max-width', widths[key])) host.style.setProperty(name, widths[key]);
    else host.style.removeProperty(name);
  }
  // Header, transcript and composer fill separate hosts, so they load together.
  await Promise.all([
    mountChatHeader(host.querySelector('.chat-panel-head'), profile, configAgent,
      Boolean(transport?.request && !transport.sharing && !host.dataset.chatPreview)),
    mountMessages(host.querySelector('#chat-messages'), profile, configAgent),
    mountComposer(host.querySelector('#composer'), profile, configAgent),
  ]);
  // The surface draws first; the session attaches when it answers: the linked or most recent
  // session, until the session shelf chooses another.
  const agentId = mountAgent || 'shared_default';
  const request = transport?.request || api;
  const meta = agentMeta || await agentIdentity(request, agentId);
  // The header's agent details (or name and avatar) show the mounted agent.
  for (const element of host.querySelectorAll('.chat-panel-head [data-chat-control]')) element.showAgent?.(meta);
  // The Chat options button shows this agent's avatar; one mounted later reads it from the host.
  host.chatAgentMeta = meta;
  for (const button of host.querySelectorAll('.composer-btn-chat-options')) button.showAgent?.(meta);
  // Fully configured: reveal the chat (a newer mount of this host keeps its own gate).
  if (host.dataset.chatMount === identity) {
    delete host.dataset.chatConfiguring;
    host.style.removeProperty('visibility');
    // Another agent's chat fades in where the last one was; the first one appears with the page.
    if (swapped && !matchMedia('(prefers-reduced-motion: reduce)').matches) host.animate({ opacity: [0, 1] }, { duration: 260, easing: 'ease-out' });
  }
  const attach = (chosen) => {
    // A mount replaced since (another agent, the configurator's preview) ignores its late attach,
    // such as the session request this mount started before it was replaced.
    if (host.dataset.chatMount !== identity) return Promise.resolve();
    // Keep the open session in the address bar, as the legacy app did, so a reload restores it.
    showSession(host, chosen?.id);
    // Attaches run one after another: one started while another still connects (a phone waking
    // fires focus and visibilitychange, and each may remount) would find no disconnect yet and
    // leave both views drawing activity groups into the same transcript.
    const run = (host.chatAttaching || Promise.resolve()).then(() => {
      host.disconnectChat?.();
      host.disconnectChat = null;
      return connectSession(host, agentId, chosen, transport || {})
        .then((disconnect) => { host.disconnectChat = disconnect; })
        .catch((error) => {
          console.warn('chat: session unavailable', error);
          host.querySelector('#chat-messages')?.showStatus?.(`This session could not open: ${error?.message || error}`);
        });
    });
    host.chatAttaching = run;
    return run;
  };
  host.attachChat = attach;
  // A remount for another agent replaces the previous mount's listeners.
  host.chatEvents?.abort();
  host.chatEvents = new AbortController();
  const { signal } = host.chatEvents;
  // The header title draws the open session as the session list does, without reading that list:
  // the row comes from the attach and the session's summary, then from the stream's
  // session_updated summary (a new flag, notification or title), and the run state from the
  // chat's runs; a settled run reads the summary once more in case a push was missed.
  let row = null;
  let live = false;
  // Redraws the header title only when the row it shows actually changed.
  let shownRow = '';
  // Which session list views this agent shows (`views` in chat-sessions.json), once read.
  let listViews = null;
  const showRow = () => {
    const title = host.querySelector('.chat-session-title');
    const drawn = JSON.stringify(row);
    if (!title?.showSession || (drawn === shownRow && title.dataset.shown === '1')) return;
    shownRow = drawn;
    title.dataset.shown = '1';
    title.showSession(row, meta, listViews);
  };
  // A summary has every list-row field but the run state, which the runs keep current.
  const adopt = (summary) => {
    if (!summary?.id || summary.id !== host.dataset.session) return;
    row = { ...row, ...summary, run_status: row?.run_status ?? summary.run_status, run_started_at: row?.run_started_at ?? summary.run_started_at };
    showRow();
  };
  const fetchRow = (id) => (transport?.request || api)('/sessions/' + encodeURIComponent(id) + '?view=summary')
    .then((data) => adopt(data.session)).catch(() => {});
  host.addEventListener('chat:session', (event) => {
    const { session } = event.detail;
    row = session;
    live = false;
    host.classList.remove('session-live');
    showRow();
    void loadFlagCatalog(transport?.request || api).then(showRow);
    void fetchRow(session.id);
  }, { signal });
  host.addEventListener('chat:session-row', (event) => adopt(event.detail?.session), { signal });
  window.addEventListener('v3:agent-identity-changed', (event) => {
    const next = event?.detail?.agent;
    if (!next?.id || next.id !== agentId) return;
    if (!meta) return;
    meta.name = next.name || meta.name;
    meta.description = next.description ?? meta.description;
    meta.avatar_color = next.avatar_color || meta.avatar_color;
    meta.avatar_image = next.avatar_image ?? meta.avatar_image;
    host.chatAgentMeta = meta;
    for (const mark of host.querySelectorAll('.composer-btn-chat-options, .chat-panel-head [data-chat-control]')) mark.showAgent?.(meta);
    // With no session open yet there is no title row to redraw.
    if (row) showRow();
  }, { signal });
  // Right-click or long-press anywhere in the header: the session list's options for the open
  // session, after move, minimize and close when the chat is in a corner window.
  const mutate = async (item, action, fields = {}) => {
    await mutateSession(request, item, action, fields);
    await fetchRow(item.id);
    // The Sessions page beside this chat reads its list again.
    window.dispatchEvent(new Event('v3:sessions-changed'));
  };
  const failed = (error) => host.querySelector('#chat-messages')?.dispatchEvent(new CustomEvent('chat:note', { bubbles: true, detail: { message: error.message } }));
  // The header lets the pointer through to the transcript under it, so the menu goes by position:
  // any right-click or long press inside the header's area, but not in a session shelf lying over it.
  const head = host.querySelector('.chat-panel-head');
  const sessionLists = await loadChatConfig('chat-sessions.json', { agent: configAgent, profile });
  listViews = sessionLists.views || null;
  if (listViews && row) { shownRow = ''; showRow(); }
  bindSessionMenu(host, {
    rowAt: (event) => {
      if (event.target.closest?.('.chat-shelf, .chat-shelf-backdrop')) return null;
      const box = head.getBoundingClientRect();
      const inside = event.clientX >= box.left && event.clientX <= box.right && event.clientY >= box.top && event.clientY <= box.bottom;
      return inside ? head : null;
    },
    itemFor: () => (row?.id ? row : {}),
    leadFor: (head) => windowMenuRows(head),
    orderFor: () => sessionLists.menu?.order || null,
    modeFor: () => readMode(listViews),
    actionsFor: (item, title) => ({
      pin: () => mutate(item, 'patch', { pinned: !item.pinned }),
      rename: () => {
        const label = title.querySelector('.session-row-title-label');
        if (label) renameInline(label, item, (text) => void mutate(item, 'patch', { title: text }).catch(failed));
      },
      refresh: () => fetchRow(item.id),
      flag: (changes) => mutate(item, 'patch', changes),
      settle: () => mutate(item, 'patch', { settled: !item.settled }),
      archive: () => mutate(item, 'archive'),
      unarchive: () => mutate(item, 'unarchive'),
      ...(transport?.request ? {} : { leave: () => leaveChat(item.id, title) }),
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
    if (!!active !== live) {
      live = !!active;
      // The one session-activity signal: the stop button, activity glimmer and title spinner follow it.
      host.classList.toggle('session-live', live);
      document.dispatchEvent(new CustomEvent('chat:session-live', { detail: { live, host } }));
      if (!live) void fetchRow(row.id);
    }
  }, { signal });
  // The app lists every agent's sessions, so opening another agent's session mounts that agent's
  // chat; a widget stays bound to the agent it was installed for and only has its own rows.
  const startAgent = transport || host.dataset.chatLockAgent ? null : async (chosen, item) => {
    if (chosen === agentId) { if (item.id !== host.dataset.session) await attach(item); return; }
    await mountChat(host, mount, chosen, transport, item);
  };
  // Open a session row in this chat, in place: the shelf and the Sessions page both use it.
  host.openSession = async (item) => {
    if (item.id === host.dataset.session) return;
    if (startAgent && item.agent_id && item.agent_id !== agentId) return startAgent(item.agent_id, item);
    return attach(item);
  };
  let starting = false;
  host.addEventListener('chat:new-session', () => {
    if (starting) return;
    starting = true;
    void request('/sessions', 'POST', { agent_id: agentId, client_request_id: crypto.randomUUID(), reuse_draft: true })
      .then((item) => host.openSession({ ...item, agent_id: agentId })).catch(failed).finally(() => { starting = false; });
  }, { signal });
  host.addEventListener('chat:session-shelf', (event) => {
    void import('./session/shelf.js').then(({ openShelf }) => openShelf({
      agentId,
      current: host.dataset.session,
      trigger: event.target,
      request: transport?.request,
      profile: transport ? profile : undefined,
      agents: startAgent ? () => request('/models/agents') : null,
      startAgent,
      agentMeta: meta,
      views: listViews,
      // The corner chat's window keeps its shelf inside the window; elsewhere it opens inside the
      // card, so the card's corners, border and margin frame it like the rest of the chat.
      container: host.dataset.chatLockAgent ? host : host.querySelector(':scope > .chat-surface'),
      select: (item) => { void host.openSession(item); },
    }));
  }, { signal });
  // Once the page is idle, the shelf's code, styles and first page are fetched, so it opens on rows.
  const prefetchShelf = () => {
    if (signal.aborted) return;
    void import('./session/shelf.js').then(({ prefetchShelf }) => prefetchShelf({
      agentId, views: listViews, request: transport?.request, profile: transport ? profile : undefined, agents: startAgent ? () => request('/models/agents') : null,
    })).catch(() => {});
  };
  if (window.requestIdleCallback) requestIdleCallback(prefetchShelf, { timeout: 5000 });
  else setTimeout(prefetchShelf, 2000);
  if (!transport) watchConfig(host, { mount, agent, configAgent, profile, signal, transport, current: () => row || (host.dataset.session ? { id: host.dataset.session } : null) });
  // The app's own colours follow this chat (shell/app-palette.js), but not a corner chat, a preview
  // or a website widget. A mount still looking for its session waits: that may be another agent's.
  // One told to open none (a phone's hidden column) is not the open chat and says nothing.
  const announceColours = () => {
    if (transport || host.dataset.chatSecondary || host.dataset.chatPreview || host.dataset.chatMount !== identity) return;
    document.dispatchEvent(new CustomEvent('chat:look-applied', { detail: { host, agent: configAgent, config } }));
  };
  if (opening) announceColours();
  if (opening) void attach(opening);
  else if (transport?.connect !== false && !skipOpenSession) void requestedSession(!transport, mountAgent === window.__webagentChatAgent ? mountAgent : '').then((session) => {
    if (session?.unavailable) {
      announceColours();
      void import('../shell/open-chat.js').then(({ openRefused }) => openRefused(host, session.id))
        .catch((error) => console.warn('chat: the linked session could not open', error));
    } else if (session?.agent_id && session.agent_id !== agentId) {
      // Another agent's session: that agent's own name and avatar are read for its chat.
      void mountChat(host, mount, session.agent_id, transport, session);
    } else {
      announceColours();
      attach(session);
    }
  });
  return host;
}

/* When the tab is shown again, the mount's files are revalidated (no polling). A changed file means
   the app's or the agent's look moved while the chat was open, so the chat mounts again on the same
   session; the partial structure of a swapped look is not repainted piecemeal. A draft being typed
   is never thrown away: the check simply waits for the next time the tab is shown. */
function watchConfig(host, { mount, agent, configAgent, profile, signal, transport, current }) {
  // Whether the person is typing anywhere on the page (a panel field, a rename field) or holds a
  // composer draft: a remount would drop that field, so the look waits until they leave it.
  const editing = () => {
    const active = document.activeElement;
    return Boolean(host.querySelector('.composer-input')?.value)
      || Boolean(active && (active.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(active.tagName)));
  };
  let deferred = false;
  const check = async () => {
    if (document.visibilityState === 'hidden' || !host.isConnected || host.dataset.chatMount !== `${profile}|${agent}`) return;
    // Checked before revalidating: a revalidated file answers unchanged next time, so a skipped
    // remount would never come back.
    if (editing()) { deferred = true; return; }
    if (!(await refreshMount(configAgent, profile))) return;
    if (editing()) { deferred = true; return; }
    deferred = false;
    host.dataset.chatMount = '';
    await mountChat(host, mount, agent, transport, current());
  };
  document.addEventListener('visibilitychange', check, { signal });
  window.addEventListener('focus', check, { signal });
  // A look held back while typing applies once focus leaves every field.
  document.addEventListener('focusout', () => {
    if (!deferred) return;
    setTimeout(() => { if (deferred && !editing()) void check().catch(() => {}); }, 0);
  }, { signal });
  // Push: the chat stream says the look moved. The tab that painted it knows the version it
  // drew, so an equal version is ignored; a hidden tab waits for its existing focus check, a
  // typed draft is never thrown away, and the repaint waits a random moment so a whole user
  // base does not refetch the same files together.
  let painted = '';
  let liveUpdate = null;
  let waiting = null;
  host.addEventListener('chat:look-painted', event => {
    painted = event.detail?.version || '';
    if (event.detail?.live_update) liveUpdate = event.detail.live_update;
  }, { signal });
  host.addEventListener('chat:look-changed', event => {
    if (event.detail?.live_update) liveUpdate = event.detail.live_update;
    const decision = lookAction({version: event.detail?.version || '', painted, liveUpdate, waiting,
      hidden: document.visibilityState === 'hidden' || !host.isConnected,
      draft: editing()});
    if (decision.action === 'defer') deferred = true;
    if (decision.action !== 'wait') return;
    waiting = window.setTimeout(() => {
      waiting = null;
      void check().catch(() => { /* a failed refetch keeps the current look */ });
    }, decision.jitter_ms ? Math.random() * decision.jitter_ms : 0);
  }, { signal });
}
