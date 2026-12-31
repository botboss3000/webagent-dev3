// What an owner sees of catalog models on the agent's Model page: the final price per model from the billing
// service, "Needs Plus or credit" on the ones they cannot use, no cost of the app's own, and a first step for
// an agent without a model. Phone and computer; the server is a fake. SHOTS=<folder> keeps pictures.
import test from 'node:test';
import assert from 'node:assert/strict';
import http from 'node:http';
import fs from 'node:fs/promises';
import path from 'node:path';

const { chromium } = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(new URL('../../../../', import.meta.url).pathname);
const links = (await fs.readFile(path.join(root, 'web/index.html'), 'utf8')).match(/<link rel="stylesheet"[^>]*>/g).join('');
const server = http.createServer(async (req, res) => {
  try {
    const u = new URL(req.url, 'http://localhost').pathname;
    if (u === '/') { res.setHeader('content-type', 'text/html'); res.end(`<!doctype html><meta name="viewport" content="width=device-width,initial-scale=1">${links}<link rel="stylesheet" href="/web/components/models/models-base.css"><link rel="stylesheet" href="/web/components/models/model-table.css"><link rel="stylesheet" href="/web/pages/shared/agents.css"><link rel="stylesheet" href="/web/pages/shared/settings-look/settings-look.css"><body style="overflow:auto;background:var(--bg-0)"><main id="host" class="agent-look" style="padding:12px;max-width:900px"></main>`); return; }
    if (u.startsWith('/config/')) { res.setHeader('content-type', 'application/json'); res.end('{}'); return; }
    const file = path.resolve(root, '.' + u);
    if (!file.startsWith(path.join(root, 'web') + '/')) throw Error('outside');
    res.setHeader('content-type', file.endsWith('.css') ? 'text/css' : 'text/javascript'); res.end(await fs.readFile(file));
  } catch { res.statusCode = 404; res.end('missing'); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const browser = await chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_PATH, args: ['--no-sandbox'] });
test.after(async () => { await browser.close(); await new Promise((resolve) => server.close(resolve)); });

const RATE = { entry_id: 'cloud', model: 'cloud-1', input: 3750000, cached_input: 375000, cache_write: null, output: 18750000,
  long_context: { above_input_tokens: 200000, input: 7500000, cached_input: 750000, cache_write: null, output: 28125000 } };
const CLOUD = { id: 'platform:cloud', origin: 'platform', display_name: 'Cloud model', transport: 'deepseek', capabilities: ['text'] };
const LABEL = 'Needs Plus or credit';

/** The page for an agent of `u1`. `roster`: its models; `label`: why catalog models are locked;
 * `closed`: the catalog model is for administrators only; `open`: they can be chosen. */
async function open(width, { roster = [], label = null, usable = false, closed = false, billing = false, byo = true } = {}) {
  const page = await browser.newPage({ viewport: { width, height: 900 }, hasTouch: width < 800, isMobile: width < 800, reducedMotion: 'reduce' }), errors = [];
  page.setDefaultTimeout(6000); page.on('pageerror', (error) => errors.push(error.message));
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.evaluate(async ({ roster, label, usable, closed, billing, byo, RATE, CLOUD }) => {
    window.asked = [];
    const setup = { roster: { agent_id: 'one', entry_ids: roster, roles: roster.length ? { standard: { entry_id: roster[0] } } : {}, efforts: {}, aliases: {}, compaction: {} }, compaction: {} };
    const entry = (id, owner, connection, name) => ({ id, owner_id: owner, connection_id: connection, upstream_model: name, display_name: name, capabilities: ['text'], allowed_agents: ['one'], revision: 1 });
    const connection = (id, owner) => ({ id, owner_id: owner, transport: 'deepseek', credential_ref: '', allowed_agents: ['one'], revision: 1, revoked: false });
    const cloud = entry('platform:cloud', 'app', 'platform:cloud', 'Cloud model'), entries = { 'platform:cloud': cloud, m1: entry('m1', 'u1', 'c1', 'My own') };
    const routes = {
      '/models/agents/one/identity': () => ({ member_access: {}, execution_modes: [] }),
      '/agents/one/embed': () => ({ config: { enabled: false } }),
      '/models/catalog': () => ({ can_manage: true, caller_id: 'u1', agent_owner_id: 'u1',
        // The shared health answer calls every refused catalog model inactive.
        health: roster.includes('platform:cloud') && !usable ? { 'platform:cloud': { active: false, credit: true, reason: closed ? 'administrators_only' : 'catalog_credit', can_clear: false } } : {}, adoptions: {}, catalog_label: label, available_entries: roster.filter((id) => usable || id === 'm1'),
        catalog: { entries: Object.fromEntries(roster.map((id) => [id, entries[id]])), connections: { c1: connection('c1', 'u1'), 'platform:cloud': connection('platform:cloud', 'app') },
          agent_models: { one: setup.roster }, platform_sources: roster.includes('platform:cloud') ? { 'platform:cloud': { entry: { id: 'cloud', display_name: 'Cloud model' } } } : {} } }),
      '/models/agents/one/model-draft': () => ({ revision: 0, draft: structuredClone(setup), published: structuredClone(setup), stale: false, problems: [], pending_keys: [], fixed_tokens: 0,
        models: Object.fromEntries(roster.map((id) => [id, { name: entries[id].display_name, context_tokens: 128000, max_output_tokens: 8192, limits: { output_tokens: 4096, trigger_tokens: 100000 } }])),
        defaults: { trigger_percent: 60, ceiling_tokens: 128000, output_tokens: 4096, tail_percent: 15, tail_floor_tokens: 8000, summary_tokens: 4000, max_summary_tokens: 16000, summary_reserve_tokens: 16000, merge_percent: 15, merge_floor_tokens: 8000, min_fold_tokens: 1000 } }),
      '/models/providers': () => ({ providers: [{ provider: 'deepseek', name: 'DeepSeek', base_url: 'https://api.deepseek.com', validated: true, efforts: [], models: [] }] }),
      '/models/me/catalog': () => ({ entries: [], can_byo: byo, available_platform_models: usable ? [CLOUD] : [], locked_platform_models: label?.startsWith('Needs') && !closed ? [CLOUD] : [], locked_label: label?.startsWith('Needs') ? label : null, selected_platform_ids: [], aliases: {}, revision: 1, default_entry_id: null }),
      '/models/agents/one/credentials': () => ({ credentials: [] }),
      '/models/bridge/clients': () => ({ clients: [] }),
      '/billing': () => ({ configured: billing, connected: billing, offers: [], summary: null }),
      '/billing/rates': () => ({ rates: [RATE] }),
      // The server says nothing of what the catalog model cost.
      '/usage/models/totals': (query) => ({ results: JSON.parse(query.get('items')).map(({ entry_id }) => ({ total_input_tokens: 5000, total_output_tokens: 700, total_cost_usd: entry_id === 'm1' ? 1.25 : 0 })) }),
    };
    const request = async (url) => {
      const [route, query] = url.split('?'); window.asked.push(route);
      if (/^\/models\/connections\//.test(route)) return { connected: true, account_email: '' };
      if (!routes[route]) throw Object.assign(Error('Unstubbed ' + url), { status: 404 });
      return routes[route](new URLSearchParams(query));
    };
    const { mountSelectionTable } = await import('/web/pages/agent/agent-models/page.js');
    await mountSelectionTable(document.getElementById('host'), { request, agentId: 'one', onAssignment: async () => {} });
  }, { roster, label, usable, closed, billing, byo, RATE, CLOUD });
  return { page, width, asked: () => page.evaluate(() => window.asked), row: (id) => page.locator(`[data-entry-id="${id}"].ac-saved-injected`),
    step: page.locator('.model-first-step'), item: page.locator('.ac-model-item', { hasText: 'Cloud model' }),
    async look(name) {
      for (const theme of ['dark', 'light']) {
        await page.evaluate((light) => document.body.classList.toggle('light-mode', light), theme === 'light');
        assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth + 1), name + ': nothing sticks out sideways');
        if (process.env.SHOTS) await page.screenshot({ path: `${process.env.SHOTS}/${name}-${width}-${theme}.png`, fullPage: true, animations: 'disabled' });
      }
    },
    done: async () => { assert.deepEqual(errors, []); await page.close(); } };
}

for (const width of [390, 1280]) {
  test(`a catalog model the owner cannot use says what opens it, at ${width}px`, { timeout: 60000 }, async () => {
    const p = await open(width, { roster: ['platform:cloud', 'm1'], label: LABEL, billing: true });
    const badge = p.row('platform:cloud').getByRole('link', { name: LABEL });
    assert.equal(await badge.getAttribute('href'), '/app?tab=account&billing=buy');
    assert.equal(await p.row('m1').locator('.ac-model-locked').count(), 0, 'their own model is not touched');
    assert.equal(await p.row('platform:cloud').locator('.ac-health-badge, .ac-saved-notice:visible').count(), 0, 'nothing says the same in fewer words');
    await p.page.waitForFunction(() => document.querySelector('[data-entry-id="m1"] .ac-saved-usage-cost')?.textContent.includes('$1.25'));
    assert.equal(await p.row('platform:cloud').locator('.ac-saved-usage-cost .ac-saved-usage-v').textContent(), '—', 'its cost is not known, not nothing');
    assert.equal(await p.step.isVisible(), false);
    // In the list to add from: named, priced, and not to be chosen.
    await p.page.getByRole('button', { name: 'Add a model', exact: true }).click();
    await p.item.waitFor();
    assert.ok((await p.item.innerText()).includes('$3.75 in · $18.75 out per 1M tokens'));
    await p.item.click({ position: { x: 5, y: 5 } });
    await p.page.getByText('Cloud model: needs Plus or credit.').waitFor();
    assert.equal(await p.item.locator('input').count(), 0, 'nothing opens to add it');
    await p.look('models-locked');
    await p.done();
  });

  test(`a model for administrators only is not offered for money, at ${width}px`, { timeout: 60000 }, async () => {
    const p = await open(width, { roster: ['platform:cloud', 'm1'], label: LABEL, closed: true, billing: true }), row = p.row('platform:cloud');
    await row.locator('.ac-health-badge').getByText('Inactive').waitFor();
    assert.match(await row.locator('.ac-saved-notice').getAttribute('aria-label'), /Not available for this account/);
    assert.equal(await p.page.locator('.ac-model-locked').count(), 0);
    await p.look('models-closed');
    await p.done();
  });

  test(`the owner's final price in a model's details, at ${width}px`, { timeout: 60000 }, async () => {
    const p = await open(width, { roster: ['platform:cloud', 'm1'], usable: true, billing: true });
    assert.equal(await p.page.locator('.ac-model-locked').count(), 0);
    await p.row('platform:cloud').locator('.ac-saved-name-click').click();
    const line = p.row('platform:cloud').locator('.ac-model-meta-priceline'); await line.waitFor();
    const text = await line.innerText();
    for (const part of ['$3.75 in · $18.75 out per 1M tokens', 'cached input $0.375', 'requests above 200,000 input tokens: $7.5 in · $28.125 out per 1M tokens']) assert.ok(text.includes(part), text);
    assert.ok(!text.includes('cache write'), 'a price that does not exist is not named');
    assert.doesNotMatch(await p.row('platform:cloud').innerText(), /\$0(?![.\d])/);
    await p.look('models-price');
    await p.done();
  });

  test(`an agent without a model gets a first step, at ${width}px`, { timeout: 60000 }, async () => {
    const locked = await open(width, { label: LABEL, billing: true });
    await locked.step.getByText('Connect your own model').waitFor();
    assert.ok((await locked.step.innerText()).includes('Or use a catalog model: it needs Plus or credit.'));
    assert.equal(await locked.step.getByRole('link', { name: 'See plan and credit' }).getAttribute('href'), '/app?tab=account&billing=buy');
    await locked.item.waitFor(); await locked.page.getByText('Needs Plus or credit to use these models.').waitFor(); await locked.look('first-step-needs-plus'); await locked.done();

    const plus = await open(width, { usable: true, billing: true });
    await plus.step.getByText('Pick a catalog model below.').waitFor();
    assert.equal(await plus.step.getByRole('link').count(), 0);
    await plus.look('first-step-catalog'); await plus.done();

    // Billing is off: nothing is offered for money and no price is asked for.
    const off = await open(width, { label: 'Not in your plan' });
    await off.step.getByText('Connect your own model').waitFor();
    assert.ok(!/Plus|credit/.test(await off.step.innerText()));
    await off.look('first-step-own-model');
    assert.ok(!(await off.asked()).includes('/billing/rates'));
    await off.done();
  });
}

test('without a reason for this reader the row says only that the model is inactive', { timeout: 30000 }, async () => {
  const p = await open(1280, { roster: ['platform:cloud'] }), row = p.row('platform:cloud');
  assert.equal(await row.locator('.ac-health-badge').textContent(), 'Inactive');
  assert.equal(await row.locator('.ac-model-locked').count(), 0);
  await p.done();
});

test('without billing a catalog model has no price, and one the plan leaves out says so without selling', { timeout: 30000 }, async () => {
  const p = await open(1280, { roster: ['platform:cloud'], label: 'Not in your plan' }), row = p.row('platform:cloud');
  assert.equal(await row.locator('.ac-model-locked').textContent(), 'Not in your plan');
  assert.equal(await row.getByRole('link').count(), 0);
  await row.locator('.ac-saved-name-click').click(); await row.locator('.ac-model-meta-list').waitFor();
  assert.equal(await row.locator('.ac-model-meta-priceline').count(), 0);
  await p.done();
});
