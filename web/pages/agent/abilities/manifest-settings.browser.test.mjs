// Every ability whose manifest declares config.settings shows each setting on its Abilities
// page (no allow-list), editable at the Operator level and read-only at other levels. The UI
// test container has no abilities/ folder, so the abilities are fixtures: every setting type,
// and ids the page has never named, including a brand-new one.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';

const root = new URL('../../../../', import.meta.url);

const abilities = [
  { id: 'automation', config: { settings: [
    { key: 'allow_recurring_schedules', label: 'Recurring schedules', type: 'boolean', default: true },
    { key: 'max_automations_per_user', label: 'Automations per user', type: 'number', min: 1, max: 200, step: 1, default: 20 },
  ] } },
  { id: 'brand_new_ability', config: { settings: [
    { key: 'mode', label: 'Fixture mode', type: 'select', default: 'a',
      options: [{ value: 'a', label: 'A' }, { value: 'b', label: 'B' }] },
    { key: 'note', label: 'Fixture note', type: 'text', default: '' },
    { key: 'share', label: 'Fixture share', type: 'number', min: 0.01, max: 0.5, step: 0.01, default: 0.05 },
  ] } },
];

const html = `<!doctype html><html><body><div id="host"></div><script type="module">
import { buildAdministratorControls } from '/web/pages/agent/abilities/administrator.js';
window.render = (ability, levelId) => {
  const status = document.createElement('div');
  const panel = buildAdministratorControls({ ability, data: { authority: { can_manage: true }, agent_id: 'a',
    settings: {}, revision: 1 }, repository: null, request: async () => ({}), scope: '/api/v3/agents/a',
    levelId, status, rerender: () => {} });
  const host = document.getElementById('host');
  host.replaceChildren(...(panel ? [panel] : []));
  const controls = [...host.querySelectorAll('input, select, textarea, button, [contenteditable="true"]')];
  // View toggles (aria-expanded) show or hide parts of a row; they change no setting.
  const open = controls.filter(c => !c.disabled && !c.hasAttribute('aria-expanded'));
  // The ability's page moves these rows, found as the shared List's, in front of its tools.
  const rows = panel ? [...panel.querySelectorAll(':scope > .list-row')].map(row => row.textContent).join(' | ') : '';
  return { text: host.textContent, rows, controls: controls.length, enabled: open.length, open: open.map(c => c.outerHTML.slice(0, 120)) };
};
window.ready = true;
</script></body></html>`;

function serve() {
  const server = http.createServer(async (req, res) => {
    const path = new URL(req.url, 'http://x').pathname;
    if (path === '/') { res.setHeader('content-type', 'text/html'); res.end(html); return; }
    if (!path.startsWith('/web/')) { res.statusCode = 404; res.end(); return; }
    try {
      const body = await fs.readFile(new URL('.' + path, root));
      res.setHeader('content-type', path.endsWith('.css') ? 'text/css' : 'text/javascript');
      res.end(body);
    } catch { res.statusCode = 404; res.end(); }
  });
  return new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server)));
}

test('every declared ability setting is shown, editable only at the Operator level', async () => {
  const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH || undefined });
  const server = await serve();
  try {
    const page = await browser.newPage();
    await page.goto(`http://127.0.0.1:${server.address().port}/`);
    await page.waitForFunction(() => window.ready === true);
    for (const ability of abilities) {
      const operator = await page.evaluate(([a]) => window.render(a, 'operator'), [ability]);
      for (const item of ability.config.settings) {
        assert.ok(operator.text.includes(item.label), `${ability.id}: ${item.key} (${item.label}) is not shown`);
        assert.ok(operator.rows.includes(item.label), `${ability.id}: ${item.key} is not a list row, so the ability's page leaves it out`);
      }
      assert.ok(operator.enabled > 0, `${ability.id}: no editable control at the Operator level`);
      const member = await page.evaluate(([a]) => window.render(a, 'member'), [ability]);
      assert.equal(member.enabled, 0, `${ability.id}: a control is editable at another level: ${member.open.join(" | ")}`);
    }
    // A setting that means nothing beside another one is out of sight, and what it holds is kept.
    const paired = { id: 'paired', config: { settings: [
      { key: 'open', label: 'Open to all', type: 'boolean', default: false },
      { key: 'list', label: 'Only these', type: 'text', default: 'a.example', hidden_when: { open: true } },
    ] } };
    await page.evaluate(([a]) => window.render(a, 'operator'), [paired]);
    const listed = page.locator('.list-row', { hasText: 'Only these' });
    const flip = () => page.locator('.list-row', { hasText: 'Open to all' }).locator('input').click({ force: true });
    assert.equal(await listed.evaluate(row => row.hidden), false);
    await flip();
    await page.waitForFunction(() => [...document.querySelectorAll('.list-row')].some(row => row.hidden), null, { timeout: 5000 });
    assert.match(await listed.locator('textarea').inputValue(), /a\.example/);
    await flip();
    await page.waitForFunction(() => ![...document.querySelectorAll('.list-row')].some(row => row.hidden), null, { timeout: 5000 });
  } finally {
    server.close();
    await browser.close();
  }
});
