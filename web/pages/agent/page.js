// One agent's page at #/agents/<id>/<page>: the sidebar lists the agent's pages (catalog.json); the
// shell header shows the agent's name and the page's ("Garden planner > Abilities") and the selected page fills the content area. An address
// with no page, or one this viewer may not open, goes to the agent's landing page (its Dashboard).
// Operator pages ("operator": true) show only to the agent's managers; the server refuses everyone
// else as well. Pages that moved (the former Identity page's sections, the Guest Archive) redirect
// to the page that holds them now (shell/legacy-url.js).

import { api } from '../../shell/api.js';
import { showPageName } from '../../content/content.js';
import { mountPageAssets } from '../../shell/page-assets.js';
import { IDENTITY_MOVED, PAGES_MOVED } from '../../shell/legacy-url.js';
import { agentPageAllowed, landingPage, loadAgentPages } from './catalog.js';
import { renderDashboard } from './dashboard/page.js';
import { renderDesignerPage } from './chat-designer/page.js';
import { renderEmbedding } from './embedding/page.js';
import { mountSelectionTable } from './agent-models/page.js';
import { renderAbilities } from './abilities/page.js';
import { renderConnections } from './connections/page.js';
import { renderMembers } from './members/page.js';
import { renderArtifacts } from './artifacts/page.js';
import { renderBrowser } from './browser/page.js';
import { renderPermissionsActions } from './permissions-actions/page.js';
import { findMissing, renderStopped } from './stopped/page.js';

export const meta = { title: 'Agent' };

const SHARED = '../shared/';
const COMPONENTS = '../../components/';
const CSS = [
  'agent-page.css', SHARED + 'agents.css', SHARED + 'abilities/ability-table.css', SHARED + 'compaction.css',
  'connections/connections.css', 'dashboard/dashboard.css', 'dashboard/profile.css', 'embedding/embedding.css',
  'stopped/stopped.css', SHARED + 'settings-look/settings-look.css', SHARED + 'settings-look/records.css',
  ...['config-controls/config-controls.css', 'config-rows/config-rows.css', 'subpage-list/subpage-list.css', 'page-search/page-search.css', 'list/list.css',
    'skeleton/skeleton.css', 'plan-panel/plan-panel.css', 'expand-list/expand-list.css', 'actions/actions-list.css',
    'models/models-base.css', 'models/model-table.css', 'models/model-analytics.css', 'models/model-menu.css', 'models/save-indicator.css',
    'tooltip/tooltip.css', 'config-text/config-text.css', 'models/delete-control.css'].map((name) => COMPONENTS + name),
];

const VIEWS = {
  dashboard: (host, agentId) => renderDashboard(host, api, { agentId }),
  'chat-designer': (host, agentId) => renderDesignerPage(host, api, { agentId }),
  embedding: (host, agentId) => renderEmbedding(host, api, { agentId }),
  'agent-models': (host, agentId) => mountSelectionTable(host, { request: api, agentId, onAssignment: () => {} }),
  abilities: (host, agentId) => renderAbilities(host, api, { agentId }),
  connections: (host, agentId) => renderConnections(host, api, { agentId }),
  members: (host, agentId, agent) => renderMembers(host, api, { agentId, owned: agent?.owned === true }),
  artifacts: (host, agentId) => renderArtifacts(host, api, { agentId }),
  browser: (host, agentId, agent, ctx) => renderBrowser(host, { agentId, userId: ctx.me?.user_id || '' }),
  'permissions-actions': (host, agentId) => renderPermissionsActions(host, api, { agentId }),
};

// The table the Models page mounts keeps listeners; it is destroyed when another page opens.
let mounted = null;
// The agent and page the header names; a rename on the agent's Dashboard updates it there.
let named = { id: '', page: '' };

window.addEventListener('v3:agent-identity-changed', (event) => {
  const next = event.detail?.agent;
  if (next?.name && next.id === named.id && document.querySelector('.agent-page')) showPageName(named.page, next.name);
});

export function render(host, ctx) {
  void show(host, ctx).catch((error) => {
    const note = document.createElement('p');
    note.className = 'card-note';
    note.textContent = 'This agent page could not load: ' + error.message;
    const again = Object.assign(document.createElement('button'), { type: 'button', className: 'btn btn-sm', textContent: 'Try again' });
    again.addEventListener('click', () => { host.replaceChildren(); render(host, ctx); });
    host.append(note, again);
  });
}

async function show(host, ctx) {
  mounted?.destroy?.();
  mounted = null;
  const [agentId, requested] = (ctx.route || '').replace(/^\/agents\//, '').split('/').map(decodeURIComponent);
  // The old agent Sessions tile opened the session list; it is the shell's Sessions page now.
  if (requested === 'sessions') { window.location.replace('#/sessions'); return; }
  // A page that moved, or a former Identity section (?identitySection=), opens where it is now.
  const address = new URL(window.location.href);
  const moved = (requested === 'identity' && IDENTITY_MOVED.get(address.searchParams.get('identitySection'))) || PAGES_MOVED.get(requested);
  if (moved) {
    address.searchParams.delete('identitySection');
    address.hash = '/agents/' + encodeURIComponent(agentId) + '/' + moved;
    window.location.replace(address.href);
    return;
  }
  const agent = (ctx.agents || []).find((item) => item.id === agentId);
  named = { id: agentId, page: '' };
  if (agent?.name) showPageName('', agent.name);
  const allowed = (page) => VIEWS[page.id] && agentPageAllowed(page, agent);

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
  const waiting = Object.assign(document.createElement('p'), { className: 'card-note', textContent: 'The app is restarting. This page opens when it is back…' });
  waiting.setAttribute('role', 'status');
  let pages;
  try {
    pages = (await loadAgentPages({ onWait: () => { if (!frame.isConnected) throw Error('left'); frame.append(waiting); } })).filter(allowed);
  } catch (error) {
    if (frame.isConnected) throw error;
  } finally { waiting.remove(); }
  if (!frame.isConnected) return; // the person went to another page meanwhile
  if (!pages.length) throw Error('no pages are available for this agent');
  const selected = pages.find((page) => page.id === requested);
  if (!selected) {
    // A page left mid-load must not move the address the person has since gone to.
    if (!frame.isConnected) return;
    address.hash = '/agents/' + encodeURIComponent(agentId) + '/' + landingPage(pages).id;
    window.location.replace(address.href);
    return;
  }
  named.page = selected.title;
  showPageName(selected.title, agent?.name);
  // The browser takes the whole content area; the shell takes this off again at the next page.
  if (selected.id === 'browser' && frame.isConnected) document.body.classList.add('page-wide');
  const body = document.createElement('section');
  body.className = 'agent-page-body agent-detail-body';
  body.id = selected.panelId;
  detail.append(body);
  frame.append(detail);
  const result = await VIEWS[selected.id](body, agentId, agent, ctx);
  if (typeof result?.destroy === 'function') mounted = result;
}
