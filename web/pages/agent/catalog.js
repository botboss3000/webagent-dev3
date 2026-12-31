'use strict';

// The agent pages: catalog.json lists them (id, title, description, icon, order, panelId, type); the
// sidebar and the agent page read them from here. Operator pages ("operator": true) show only to the
// agent's managers; the server refuses everyone else as well.
export async function loadAgentPages() {
  const response = await fetch(new URL('./catalog.json', import.meta.url), { cache: 'no-store' });
  if (!response.ok) throw Error('Agent page catalog unavailable');
  const catalog = await response.json();
  if (catalog.version !== 2) throw Error('Unsupported agent page catalog version');
  const ids = new Set();
  const types = new Set(['agent_configuration', 'sessions', 'create']);
  if (!Array.isArray(catalog.pages) || !catalog.pages.length) throw Error('Agent page catalog is empty');
  for (const page of catalog.pages) {
    if (!/^[a-z][a-z0-9-]*$/.test(page.id) || ids.has(page.id) || !page.title || !page.panelId || !types.has(page.type)) throw Error('Invalid agent page catalog');
    ids.add(page.id);
  }
  for (const [id, type] of [['sessions','sessions'],['create','create']]) {
    if (!catalog.pages.some(page => page.id === id && page.type === type) || catalog.pages.filter(page => page.type === type).length !== 1) throw Error('Invalid agent page scope');
  }
  return [...catalog.pages].sort((a, b) => (a.order || 0) - (b.order || 0));
}

/**
 * Whether `agent` (a roster entry) shows `page`: operator pages only to the agent's managers, and a
 * page that needs an ability only to people who have it there, managers included.
 */
export const agentPageAllowed = (page, agent) => (agent?.canManage === true || !page.operator)
  && (page.ability !== 'browser_control' || agent?.browserControl === true);

/** The page an agent opens on when none is named: its Dashboard, else the first allowed one. */
export const landingPage = (pages) => pages.find((page) => page.id === 'dashboard') || pages[0];
