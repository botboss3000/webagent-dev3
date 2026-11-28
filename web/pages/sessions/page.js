// All sessions, moved from ui/main-panel/agents/pages/sessions/ (the old shell imports
// mount.js from here). Until the new chat panel opens conversations, a session opens in /app.

import { api } from '../../shell/api.js';
import { mountPageAssets } from '../../shell/page-assets.js';

export const meta = { title: 'All sessions', legacyIds: ['tab-agents', 'sessions-section'] };

const SHARED = '../../ui-components/shared/';

export async function start(mount) {
  await mountPageAssets(mount, import.meta.url, {
    css: ['sessions.css', 'sessions-search.css', `${SHARED}search-field/search-field.css`,
      `${SHARED}models/delete-control.css`, `${SHARED}skeleton/skeleton.css`],
  });
  // Loaded here, not at import, so the start page's title shows before the table code arrives.
  const [{ mountSessionsPage }, me, agents] = await Promise.all([import('./mount.js'), api('/auth/me'), api('/models/agents')]);
  return mountSessionsPage(mount, {
    request: api,
    userId: me.user_id || me.user,
    roster: Array.isArray(agents) ? agents : agents.agents || [],
    getSessionId: () => null,
    isCurrent: () => true,
    open: (id) => { window.location.href = '/app?session_id=' + encodeURIComponent(id); },
    changed: () => window.dispatchEvent(new Event('v3:sessions-changed')),
  });
}
