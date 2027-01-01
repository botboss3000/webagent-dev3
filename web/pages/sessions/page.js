// All sessions, moved from legacy main-panel/agents/pages/sessions/ (the old shell imports
// mount.js from here). A chosen session opens in the chat, as the session shelf opens one.

import { api } from '../../shell/api.js';
import { openInChat } from '../../shell/open-chat.js';
import { mountPageAssets } from '../../shell/page-assets.js';

export const meta = { title: 'All Sessions', legacyIds: ['tab-agents'], fullBleed: true };

const SHARED = '../../components/';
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
  const roster = Array.isArray(agents) ? agents : agents.agents || [];
  // Keep the agent names and avatars of session rows current after an agent is created
  // elsewhere, without a full app reload.
  window.addEventListener('v3:agents-changed', async () => {
    const next = await api('/models/agents').catch(() => null);
    if (next) roster.splice(0, roster.length, ...(Array.isArray(next) ? next : next.agents || []));
  });
  return mountSessionsPage(mount, {
    request: api,
    userId: me.user_id || me.user,
    roster,
    getSessionId: () => null,
    isCurrent: () => true,
    open: (id) => openInChat(id),
    changed: () => window.dispatchEvent(new Event('v3:sessions-changed')),
  });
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
