// One agent's pages: a tab row from catalog.json (in the shell header) and the selected page below it, at
// #/agents/<id>/<page>. The pages moved here from legacy main-panel/agents/pages/; the old shell
// imports the same render functions. Operator pages ("operator": true) show only to the
// agent's managers, owner pages ("owner": true) to its owner and administrators; the server
// refuses everyone else as well.

import { destroyCarousels, makeCarousel } from '../../components/carousel/carousel.js';
import { api } from '../../shell/api.js';
import { mountPageAssets } from '../../shell/page-assets.js';
import { loadAgentPages } from './catalog.js';
import { renderDashboard } from './dashboard/page.js';
import { renderIdentity } from './identity/page.js';
import { mountSelectionTable } from './model/page.js';
import { renderAbilities } from './abilities/page.js';
import { renderMembers } from './members/page.js';
import { renderArtifacts } from './artifacts/page.js';
import { renderPermissionsActions } from './permissions-actions/page.js';
import { renderGuestArchive } from './guest-archive/page.js';
import { renderAgentDirectory } from './config/page.js';
import { findMissing, renderStopped } from './stopped/page.js';

export const meta = { title: 'Agent' };

const SHARED = '../../components/';
const CSS = [
  'agent-page.css', 'agents.css', 'identity/identity.css', 'abilities/ability-table.css', 'dashboard/dashboard.css',
  'guest-archive/guest-archive.css',
  'settings-look/settings-look.css',
  ...['config-controls/config-controls.css', 'config-rows/config-rows.css', 'subpage-list/subpage-list.css', 'page-search/page-search.css', 'list/list.css',
    'skeleton/skeleton.css', 'plan-panel/plan-panel.css', 'models/models-base.css', 'models/model-table.css',
    'models/model-analytics.css', 'models/model-menu.css', 'models/save-indicator.css', 'tooltip/tooltip.css', 'config-text/config-text.css',
    'models/delete-control.css'].map((name) => SHARED + name),
];

const VIEWS = {
  dashboard: (host, agentId) => renderDashboard(host, api, { agentId }),
  identity: (host, agentId) => renderIdentity(host, api, { agentId }),
  'agent-models': (host, agentId) => mountSelectionTable(host, { request: api, agentId, onAssignment: () => {} }),
  abilities: (host, agentId) => renderAbilities(host, api, { agentId }),
  members: (host, agentId) => renderMembers(host, api, { agentId }),
  artifacts: (host, agentId) => renderArtifacts(host, api, { agentId }),
  'permissions-actions': (host, agentId) => renderPermissionsActions(host, api, { agentId }),
  'guest-archive': (host, agentId) => renderGuestArchive(host, api, { agentId }),
};

// The table the Models page mounts keeps listeners; it is destroyed when another page opens.
let mounted = null;

// Starred pages, as in the old Agents tab: the viewer's saved order (/user/agent-page-favorites)
// decides which pages are tabs; Config is always one, last unless placed. Loaded once per visit.
let favorites = null;

async function loadFavorites() {
  favorites ??= api('/user/agent-page-favorites')
    .then((snapshot) => ({ ids: [...new Set(snapshot.page_ids || [])], revision: snapshot.revision, ready: true }))
    .catch(() => ({ ids: [], revision: 0, ready: false }));
  return favorites;
}

async function toggleFavorite(id) {
  const saved = await loadFavorites();
  if (!saved.ready) throw Error('Agent page preferences are unavailable. Reload to retry.');
  const ids = saved.ids.includes(id) ? saved.ids.filter((item) => item !== id) : [id, ...saved.ids];
  const result = await api('/user/agent-page-favorites', 'PUT', { page_ids: ids, expected_revision: saved.revision });
  favorites = Promise.resolve({ ids, revision: result.revision, ready: true });
}

export function render(host, ctx) {
  void show(host, ctx).catch((error) => {
    const note = document.createElement('p');
    note.className = 'card-note';
    note.textContent = 'This agent page could not load: ' + error.message;
    host.append(note);
  });
}

async function show(host, ctx) {
  mounted?.destroy?.();
  mounted = null;
  const [agentId, requested] = (ctx.route || '').replace(/^\/agents\//, '').split('/').map(decodeURIComponent);
  // The old agent Sessions tile opened the session list; it is the shell's Sessions page now.
  if (requested === 'sessions') { window.location.replace('#/sessions'); return; }
  // The former Identity row "Member access" is the Members and access page now.
  const address = new URL(window.location.href);
  if (requested === 'identity' && address.searchParams.get('identitySection') === 'member-access') {
    address.searchParams.delete('identitySection');
    address.hash = '/agents/' + encodeURIComponent(agentId) + '/members';
    window.location.replace(address.href);
    return;
  }
  const agent = (ctx.agents || []).find((item) => item.id === agentId);
  const owns = agent?.owned === true || ctx.me?.is_admin === true;
  const allowed = (page) => VIEWS[page.id] && (page.owner ? owns : agent?.canManage === true || !page.operator);

  // The old pages' CSS expects #tab-agents > #agents-detail-panel around the page body.
  const frame = document.createElement('div');
  frame.className = 'agent-page';
  frame.id = 'tab-agents';
  const detail = document.createElement('div');
  detail.id = 'agents-detail-panel';
  host.append(frame);
  await mountPageAssets(frame, import.meta.url, { css: CSS });
  // Not in the loaded roster: archived, stopped by the safety check, or not the caller's.
  if (!agent && ctx.me?.user_id) {
    const { stopped, unavailable } = await findMissing(api, agentId).catch(() => ({}));
    if (stopped) { renderStopped(frame, api, stopped, () => window.location.reload()); return; }
    if (unavailable && !ctx.me.is_admin) {
      const note = document.createElement('p');
      note.className = 'card-note';
      note.textContent = 'This agent is unavailable.';
      frame.append(note);
      return;
    }
  }
  const catalog = await loadAgentPages();
  const pages = catalog.filter(allowed);
  const directory = catalog.find((page) => page.type === 'directory');
  if (!pages.length) throw Error('no pages are available for this agent');
  const starred = (await loadFavorites()).ids;
  // The directory opens by default, as the old Agents tab did; any page can still be opened by
  // its route, and shows as a tab while it is open.
  const selected = pages.find((page) => page.id === requested) || directory;
  const tabbed = [
    ...starred.map((id) => pages.find((page) => page.id === id)).filter(Boolean),
    ...(starred.includes(directory.id) ? [] : [directory]),
  ];
  if (!tabbed.includes(selected)) tabbed.push(selected);

  const tabs = document.createElement('nav');
  tabs.className = 'agent-page-tabs';
  tabs.setAttribute('aria-label', (agent?.name || agentId) + ' pages');
  for (const page of tabbed) {
    const link = document.createElement('a');
    link.className = 'agent-page-tab';
    link.href = `#/agents/${encodeURIComponent(agentId)}/${page.id}`;
    link.textContent = page.title;
    if (page.id === selected.id) link.setAttribute('aria-current', 'page');
    tabs.append(link);
  }
  // On a phone the strip scrolls; the open tab is scrolled into view.
  requestAnimationFrame(() => tabs.querySelector('[aria-current]')?.scrollIntoView({ block: 'nearest', inline: 'nearest' }));
  const body = document.createElement('section');
  body.className = 'agent-page-body agent-detail-body';
  body.id = selected.panelId;
  detail.append(body);
  // The tab carousel sits in the shell header in place of the title; a page left mid-load
  // (frame already removed) must not leave its tabs there.
  const headSlot = document.getElementById('page-head-slot');
  if (headSlot && frame.isConnected) {
    destroyCarousels(headSlot);
    headSlot.replaceChildren(tabs);
    document.getElementById('page-title').hidden = true;
    frame.append(detail);
  } else {
    frame.append(tabs, detail);
  }
  makeCarousel(tabs);
  if (selected === directory) {
    renderAgentDirectory(body, pages,
      (id) => { window.location.hash = `#/agents/${encodeURIComponent(agentId)}/${id}`; },
      starred,
      (id) => toggleFavorite(id).then(() => { host.replaceChildren(); render(host, ctx); }).catch((error) => {
        const note = document.createElement('p');
        note.className = 'card-note';
        note.textContent = error.message;
        body.append(note);
      }));
    return;
  }
  const result = await VIEWS[selected.id](body, agentId);
  if (typeof result?.destroy === 'function') mounted = result;
}
