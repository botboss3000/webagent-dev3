// All sessions, moved from legacy main-panel/agents/pages/sessions/ (the old shell imports
// mount.js from here). A chosen session opens in the chat, as the session shelf opens one.

import { api } from '../../shell/api.js';
import { mountPageAssets } from '../../shell/page-assets.js';

export const meta = { title: 'All sessions', legacyIds: ['tab-agents'], fullBleed: true };

const SHARED = '../../ui-components/shared/';
const DROPDOWN = '../../chat/controls/session-dropdown/';

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, {
    css: ['sessions.css', 'sessions-search.css', `${SHARED}search-field/search-field.css`,
      `${SHARED}models/delete-control.css`, `${SHARED}skeleton/skeleton.css`,
      // The two-line rows with the agent avatar at the left share the old session dropdown's
      // styles, which the old app loaded on every page.
      ...['row.css', 'session-list.css', 'menu.css'].map((name) => `${DROPDOWN}${name}`)],
  });
  // Loaded here, not at import, so the start page's title shows before the table code arrives.
  const [{ mountSessionsPage }, me, agents] = await Promise.all([import('./mount.js'), api('/auth/me'), api('/models/agents')]);
  lockWheelAxis(mount, '#sessions-table-wrap');
  return mountSessionsPage(mount, {
    request: api,
    userId: me.user_id || me.user,
    roster: Array.isArray(agents) ? agents : agents.agents || [],
    getSessionId: () => null,
    isCurrent: () => true,
    open: (id) => openInChat(id),
    changed: () => window.dispatchEvent(new Event('v3:sessions-changed')),
  });
}

/**
 * Open a session without reloading the app. The chat column mounts it in place (another agent's
 * session remounts that agent's chat); a phone has no column, so its chat page opens the session.
 */
async function openInChat(id) {
  const panel = document.getElementById('chat-panel');
  if (window.matchMedia('(max-width: 800px)').matches || typeof panel?.openSession !== 'function') {
    window.__webagentOpenSession = id;
    // The address bar carries the open chat from the tap on, so a reload keeps it.
    try {
      const url = new URL(window.location.href);
      url.searchParams.set('session_id', id);
      history.replaceState(history.state, '', url.pathname + url.search + url.hash);
    } catch { /* The chat still opens; its attach writes the same parameter. */ }
    window.location.hash = '#/chat';
    return;
  }
  // Only the row: the chat panel reads the history itself when it attaches.
  const data = await api('/sessions/' + encodeURIComponent(id) + '?view=summary');
  await panel.openSession({ ...(data.session || {}), id });
}

/**
 * A trackpad swipe through the table drifts sideways; this keeps a swipe on up/down until it is
 * clearly sideways (more than `threshold` px across and mostly across), then lets it move the
 * table sideways for the rest of that swipe. A swipe ends after a short pause. Shift+wheel
 * mice send whole notches sideways, so they pass at once; pinch zoom and line-step wheels
 * are left alone. Touch keeps the browser's own direction lock.
 */
function lockWheelAxis(host, selector, threshold = 24) {
  let axis = '', dx = 0, dy = 0, timer = 0;
  host.addEventListener('wheel', (event) => {
    const scroller = event.target instanceof Element ? event.target.closest(selector) : null;
    if (!scroller || event.ctrlKey || event.deltaMode !== 0) return;
    clearTimeout(timer);
    timer = setTimeout(() => { axis = ''; dx = 0; dy = 0; }, 160);
    if (!axis) {
      dx += event.deltaX;
      dy += event.deltaY;
      if (Math.abs(dx) > threshold && Math.abs(dx) > 2 * Math.abs(dy)) axis = 'x';
      else if (Math.abs(dy) > threshold) axis = 'y';
    }
    if (axis === 'x') {
      if (!event.deltaY) return;
      event.preventDefault();
      scroller.scrollLeft += event.deltaX;
    } else if (event.deltaX) {
      event.preventDefault();
      scroller.scrollTop += event.deltaY;
    }
  }, { passive: false });
}
