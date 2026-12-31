// The Connections card on the real Connections and sharing page: the switches join the page's draft,
// a Tool guard that is off is named, and the links and the search switch follow. Also this agent's
// addresses on a person's own Permissions & Actions page. Only the server's answers are fixtures.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';

const root = new URL('../../../../', import.meta.url);
const css = ['shell/tokens.css', 'shared-assets/shared/css/design-system.css', 'pages/agent/agent-page.css', 'pages/agent/connections/connections.css', ...['agents.css', 'settings-look/settings-look.css', 'settings-look/records.css',
  'abilities/ability-table.css'].map(name => 'pages/shared/' + name), ...['button/button.css', 'card/card.css', 'grid/grid.css', 'config-controls/config-controls.css', 'config-rows/config-rows.css',
  'connected-agents/connected-agents.css', 'confirm-dialog/confirm-dialog.css', 'subpage-list/subpage-list.css', 'list/list.css', 'popover/popover.css', 'save-pill/save-pill.css', 'models/models-base.css', 'models/save-indicator.css'].map(name => 'components/' + name)];
const html = '<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">' + css.map(name => `<link rel="stylesheet" href="/web/${name}">`).join('')
  + '<body style="background:var(--bg-0);margin:0"><div id="tab-agents" style="padding:12px"><div id="agents-detail-panel"><section class="agent-page-body agent-detail-body" id="host"></section></div></div>'
  + '<script type="module" src="/fixture.js"></script>';
const fixture = `
import {renderConnections} from '/web/pages/agent/connections/page.js';
import {renderPermissionsActions} from '/web/pages/agent/permissions-actions/page.js';
const params = new URLSearchParams(location.search);
const clone = value => structuredClone(value);
const address = path => 'https://dev.webagent.example/a/basil-ember/' + path;
const addresses = {common: 'https://dev.webagent.example/mcp', a2a: address('a2a'), mcp: address('mcp')};
const levels = {operator: {id: 'operator', name: 'Operator', revision: 1, runtime: {}}, member: {id: 'member', name: 'Member', revision: 1, runtime: {}},
  visitor: {id: 'visitor', name: 'Visitor', revision: 1, runtime: {}}};
if (params.has('operator_guard_off')) levels.operator.runtime.critical_guard = false;
const puts = [];
let revision = 1;
const ladder = () => ({revision, order: ['operator', 'member', 'visitor'], levels: clone(levels)});
const outside = {enabled: !params.has('app_off'), addresses, short_name: 'basil-ember', findable: false, visitors: params.has('visitors'), can_switch: params.has('admin'), administrator_tools: params.has('admin')};
const page = () => ({authority: {can_manage: true}, agent_id: 'a', revision: 1, settings: params.has('agent_guard_off') ? {task_progress: {critical_guard: 'off'}} : {}, permissions: {revision: 1, ability_permissions: {}, tool_permissions: {}},
  capability_levels: ladder(), abilities: [], ...(params.has('designer') ? {} : {outside_agents: outside})});
const request = async (url, method = 'GET', body) => {
  const path = url.split('?')[0];
  if (method === 'PUT') {
    if (path.endsWith('/findable')) { puts.push({url, body: clone(body)}); outside.findable = body.findable; return {short_name: 'basil-ember', findable: body.findable}; }
    puts.push({url, level: clone(body.level)});
    levels[path.split('/').pop()] = clone(body.level);
    revision += 1;
    return {capability_levels: ladder()};
  }
  if (path === '/outside-agents/agents/a/connections') return {available: !params.has('app_off'), manage: !params.has('person'), short_name: 'basil-ember', more: false,
    ways: params.has('open') ? ['mcp_agent'] : [], connections: clone(connections)};
  if (method === 'DELETE') { puts.push({url}); connections = connections.filter(one => !path.endsWith('/' + one.id)); return {ended: true, stopping: false}; }
  if (path.endsWith('/access-summary')) return params.has('open') ? {outside_access: {addresses: {mcp: addresses.mcp}}} : {};
  if (path.endsWith('/saved-approvals')) return {enabled: true, revision: 1, entries: []};
  if (path.endsWith('/actions')) return {actions: []};
  if (path.endsWith('/context-composition')) return {tokens: 0, revision: 'x', groups: []};
  if (path.endsWith('/context-composition/revision')) return {revision: 'x'};
  if (path.endsWith('/slots')) return {slots: []};
  if (path.endsWith('/tool-use')) return {tools: []};
  if (/abilities(\\/effective)?$/.test(path)) return page();
  if (path === '/models/agents/a/identity') return {revision: 1, can_manage: true, shared_chat: {shareable: false, help: false}, member_access: {visitor_access: params.has('visitors')}};
  return {load_failed: true};
};
const now = Math.floor(Date.now() / 1000);
const connection = (id, over) => ({id, name: 'Claude', host: 'claude.ai', checked: true, token: false, agent_name: 'Basil', way: 'mcp_agent', created_at: now, last_used_at: now - 7300,
  expires_at: now + 86400, unused_ends_at: null, paused: null, held: null, ...over});
let connections = params.has('connections') ? [connection('c1', {person: {username: 'mira'}}), connection('c2', {name: 'ChatGPT', person: {visitor: true}}), connection('c3', {name: 'Mine'})] : [];
const host = document.getElementById('host');
window.fixture = {puts};
window.fixture.ready = (params.has('person') ? renderPermissionsActions(host, request, {agentId: 'a'})
  : renderConnections(host, request, {agentId: 'a', levelId: params.get('level') || 'member'})).catch(error => { window.fixture.error = String(error.stack); });
`;
const types = { css: 'text/css', js: 'text/javascript', svg: 'image/svg+xml', woff2: 'font/woff2' };

async function withPage(options, query, run) {
  const server = http.createServer(async (req, res) => {
    const path = new URL(req.url, 'http://x').pathname;
    if (path === '/') { res.setHeader('content-type', 'text/html'); res.end(html); return; }
    if (path === '/fixture.js') { res.setHeader('content-type', 'text/javascript'); res.end(fixture); return; }
    try { const file = await fs.readFile(new URL('.' + path, root)); res.setHeader('content-type', types[path.split('.').pop()] || 'text/plain'); res.end(file); }
    catch { res.statusCode = 404; res.end(); }
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  let browser;
  try {
    const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox'] });
    const context = await browser.newContext({ viewport: { width: 1280, height: 900 }, ...options });
    const page = await context.newPage();
    page.setDefaultTimeout(8000);
    const errors = [];
    page.on('pageerror', error => errors.push(error.message));
    await page.goto('http://127.0.0.1:' + server.address().port + '/?' + query);
    await page.evaluate(() => window.fixture.ready);
    assert.equal(await page.evaluate(() => window.fixture.error), undefined);
    await run(page);
    assert.deepEqual(errors, []);
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
}
const card = page => page.locator('.oa-card');
const toggle = (page, name) => card(page).getByRole('switch', { name }).or(card(page).getByRole('checkbox', { name }));
const phone = { viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true };
const puts = page => page.evaluate(() => window.fixture.puts);
// The save pill lists the changes behind its chevron (web/components/save-pill).
const openChanges = page => page.locator('.save-pill-more').click();
const save = page => page.locator('.save-pill-save').click();

for (const [label, options] of [['desktop', {}], ['phone', phone]]) {
  test('every way starts off and a switch waits for Save: ' + label, () => withPage(options, '', async page => {
    for (const name of ['Ask this agent (MCP)', 'Ask this agent (A2A)', 'Use its tools (MCP)']) assert.equal(await toggle(page, name).isChecked(), false, name);
    await card(page).getByText('Turn on a connection above first.').waitFor();
    // Keyboard first, then a press.
    await toggle(page, 'Ask this agent (MCP)').focus();
    await page.keyboard.press('Space');
    await card(page).getByText('Turn on a connection above first.').waitFor({ state: 'detached' });
    assert.deepEqual(await puts(page), [], 'nothing is sent before Save');
    await openChanges(page);
    await page.getByText('Member: agent connections ask this agent over MCP → on').first().waitFor();
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, 'no sideways scroll');
    await save(page);
    await page.waitForFunction(() => window.fixture.puts.length === 1);
    assert.deepEqual((await puts(page))[0].level.outside_access, { a2a: false, mcp_agent: true, mcp_tools: false });
  }));
}

test('a way switched on and off again leaves nothing to save', () => withPage({}, '', async page => {
  await toggle(page, 'Ask this agent (A2A)').press('Space');
  await card(page).getByText(/\/a2a$/).waitFor();
  await toggle(page, 'Ask this agent (A2A)').press('Space');
  await card(page).getByText(/\/a2a$/).waitFor({ state: 'detached' });
  assert.equal(await page.locator('.save-pill.has-changes').count(), 0, 'no waiting change');
  assert.deepEqual(await puts(page), []);
}));

for (const [label, options] of [['desktop', {}], ['phone', phone]]) {
  test('Links: this agent’s and the common link, with the search switch: ' + label, () => withPage(options, '', async page => {
    const shown = () => card(page).locator('.oa-address-text').allInnerTexts();
    assert.deepEqual(await shown(), ['https://dev.webagent.example/a/basil-ember/mcp', 'https://dev.webagent.example/mcp']);
    await toggle(page, 'Ask this agent (A2A)').press('Space');
    assert.equal((await shown())[1], 'https://dev.webagent.example/a/basil-ember/a2a');
    await toggle(page, 'Ask this agent (A2A)').press('Space');
    // Both MCP ways use one address.
    await toggle(page, 'Ask this agent (MCP)').press('Space');
    await toggle(page, 'Use its tools (MCP)').press('Space');
    assert.equal((await shown()).length, 2);
    if (process.env.SHOTS) { await card(page).locator('.oa-connect').scrollIntoViewIfNeeded(); await card(page).screenshot({ path: process.env.SHOTS + '/connect-' + label + '.png' }); }
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, 'no sideways scroll');
    // The search switch waits for Save as well.
    assert.equal(await toggle(page, 'Can be found by name').isChecked(), false);
    await toggle(page, 'Can be found by name').press('Space');
    await openChanges(page);
    await page.getByText('Can be found by name → on').first().waitFor();
    assert.deepEqual(await puts(page), [], 'nothing is sent before Save');
    await save(page);
    await page.waitForFunction(() => window.fixture.puts.length === 2);
    assert.deepEqual((await puts(page))[1], { url: '/models/agents/a/findable', body: { findable: true } });
    await page.waitForFunction(() => document.querySelector('input[aria-label="Can be found by name"]')?.checked);
  }));
}

test('a Tool guard that is off is named, with a link to Abilities', async () => {
  await withPage({}, '', async page => assert.equal(await card(page).getByText('Critical tools run without asking').count(), 0));
  await withPage({}, 'operator_guard_off', async page => {
    await card(page).getByText('Critical tools run without asking (set on Operator).').waitFor();
    assert.match(await card(page).getByRole('link', { name: 'Change the Tool guard in Abilities' }).getAttribute('href'), /#\/agents\/a\/abilities$/);
  });
  await withPage({}, 'agent_guard_off', page => card(page).getByText('Critical tools run without asking on this agent.').waitFor());
});

test('while the app-wide switch is off the card says who can change it and opens nothing', async () => {
  await withPage({}, 'app_off', async page => {
    await card(page).getByText('Switched off for the whole app. Ask an administrator.').waitFor();
    assert.equal(await card(page).getByRole('link').count(), 0);
    assert.equal(await toggle(page, 'Ask this agent (MCP)').isDisabled(), true);
    assert.equal(await card(page).getByText('Links, all levels').count(), 0);
  });
  await withPage({}, 'app_off&admin', async page => {
    assert.match(await card(page).getByRole('link', { name: 'All Settings' }).getAttribute('href'), /appView=all-settings/);
  });
});

test('the Visitor level says whether strangers come in, and Operator names administrator tools', async () => {
  await withPage({}, 'level=visitor', async page => {
    await card(page).getByText('Visitors can’t connect yet.').waitFor();
    assert.match(await card(page).getByRole('link', { name: 'Members and access' }).getAttribute('href'), /#\/agents\/a\/members$/);
  });
  await withPage({}, 'level=visitor&visitors', page => card(page).getByText('Works without an account.').waitFor());
  await withPage({}, 'level=operator&admin', page => card(page).getByText('Includes administrator tools.').waitFor());
  await withPage({}, 'level=member&admin', async page => assert.equal(await card(page).getByText('administrator tools').count(), 0));
});

test('the Designer agent has no card', () => withPage({}, 'designer', async page => {
  await page.getByRole('heading', { name: 'Shared conversations' }).waitFor();
  assert.equal(await card(page).count(), 0);
}));

test('a person sees this agent’s address while a way is open to them, and nothing otherwise', async () => {
  await withPage(phone, 'person&open', async page => {
    await page.context().grantPermissions(['clipboard-read', 'clipboard-write']);
    const block = page.locator('.oa-connect');
    await block.getByRole('button', { name: /^Copy the address/ }).tap();
    await block.getByText('Copied.').waitFor();
    assert.match(await page.evaluate(() => navigator.clipboard.readText()), /\/mcp$/);
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true);
  });
  await withPage({}, 'person', async page => assert.equal(await page.locator('.oa-connect').count(), 0));
});

for (const [label, options] of [['desktop', {}], ['phone', phone]]) {
  test('Connected now: who manages the agent sees everybody and cancels at once: ' + label, () => withPage(options, 'connections&open', async page => {
    const list = card(page).locator('.oa-connected');
    for (const text of ['Asks the agent (MCP) · mira', 'Asks the agent (MCP) · a visitor', 'Asks the agent (MCP) · you', 'Used 2 hours ago']) await list.getByText(text).first().waitFor();
    assert.equal(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), true, 'no sideways scroll');
    if (process.env.SHOTS) await list.screenshot({ path: `${process.env.SHOTS}/agent-list-${label}.png` });
    await list.getByRole('button', { name: /^Cancel: Claude/ }).click();
    await page.getByRole('dialog').getByText('It is somebody else’s.').waitFor();
    await page.getByRole('dialog').getByRole('button', { name: 'Cancel connection' }).click();
    await list.getByText('Claude is cancelled.').waitFor();
    assert.deepEqual(await puts(page), [{ url: '/outside-agents/agents/a/connections/c1' }]);
    await list.getByRole('button', { name: 'Create a token' }).waitFor();
  }));
}

test('a person sees Create a token only while a way is open to them', async () => {
  await withPage({}, 'person&open', page => page.locator('.oa-connect').getByRole('button', { name: 'Create a token' }).waitFor());
  await withPage({}, 'person', async page => { await page.waitForTimeout(300); assert.equal(await page.getByRole('button', { name: 'Create a token' }).count(), 0); });
});
