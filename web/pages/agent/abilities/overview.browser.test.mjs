// Live context-composition refresh: a save repaints only the chart, never the
// abilities page or the browser page. The real page module and request boundary run
// here; only the backend responses are fixtures.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';

const root = new URL('../../../../', import.meta.url);

// The save pill (web/components/save-pill): how many changes it shows, 0 at rest, and its two lists.
const pillCount = page => page.evaluate(() => document.querySelector('.save-pill.has-changes') ? +document.querySelector('.save-pill-count').textContent : 0);
const pillShows = (page, number) => page.waitForFunction(n => (document.querySelector('.save-pill.has-changes') ? +document.querySelector('.save-pill-count').textContent : 0) === n && !document.querySelector('.save-pill.is-busy'), number);
const pickLevel = async (page, name) => { await page.locator('.save-pill-level').click(); await page.getByRole('menuitemradio', { name }).click(); };
// The button says at once whether the list is open; the list itself is marked open a frame later.
const openChanges = async page => { if (await page.locator('.save-pill-more').getAttribute('aria-expanded') !== 'true') await page.locator('.save-pill-more').click(); };
const saysResult = (page, text) => page.waitForFunction(t => document.querySelector('.save-pill-result')?.textContent.includes(t) && !document.querySelector('.save-pill.is-busy'), text);

const html = `<!doctype html><html><head><link rel="stylesheet" href="/web/shell/tokens.css"><link rel="stylesheet" href="/web/shared-assets/shared/css/design-system.css"><link rel="stylesheet" href="/web/pages/agent/agent-page.css"><link rel="stylesheet" href="/web/components/button/button.css"><link rel="stylesheet" href="/web/components/card/card.css"><link rel="stylesheet" href="/web/components/grid/grid.css"><link rel="stylesheet" href="/web/components/config-controls/config-controls.css"><link rel="stylesheet" href="/web/components/config-rows/config-rows.css"><link rel="stylesheet" href="/web/components/subpage-list/subpage-list.css"><link rel="stylesheet" href="/web/components/list/list.css"><link rel="stylesheet" href="/web/components/popover/popover.css"><link rel="stylesheet" href="/web/components/scrollbars/scrollbars.css"><link rel="stylesheet" href="/web/components/select-list/select-list.css"><link rel="stylesheet" href="/web/components/tooltip/tooltip.css"><link rel="stylesheet" href="/web/components/save-pill/save-pill.css"><link rel="stylesheet" href="/web/components/page-search/page-search.css"><link rel="stylesheet" href="/web/components/skeleton/skeleton.css"><link rel="stylesheet" href="/web/components/models/models-base.css"><link rel="stylesheet" href="/web/components/models/model-analytics.css"><link rel="stylesheet" href="/web/components/models/save-indicator.css"><link rel="stylesheet" href="/web/components/rich-text-editor/rich-text-editor.css"><link rel="stylesheet" href="/web/pages/shared/agents.css"><link rel="stylesheet" href="/web/pages/shared/abilities/ability-table.css"><link rel="stylesheet" href="/web/pages/shared/settings-look/settings-look.css"></head><body><main style="position:relative;height:100vh;overflow:hidden"><div class="content-body" style="height:100%;overflow-y:auto"><div id="host"></div></div></main><script type="module" src="/fixture.js"></script></body></html>`;

const fixture = `
import {renderAbilities} from '/web/pages/agent/abilities/page.js';

const clone = value => structuredClone(value);
let revision = 1;
let levelsRevision = 1;
let operatorLevel = {name:'Operator'};
let compositionReads = 0;
const newSlots = [];
let visitorLevel = {id:'visitor',name:'Visitor'};
let refuse = '';
let slow = false;
const requests = [];
const abilityRows = () => [
  {id:'base',name:'Base',description:'Core tools and loaders',group:'core',group_name:'Core',
   visibility:'loaded',readiness:'ready',installed:true,declared:true,configured:true,
   has_skill:true,skill_visibility:'loaded',default:'on',default_mode:'loaded',
   general_skills:[{skill_id:'core',title:'Skill',when_to_use:'',mode:'loaded'}], selectable_skills:['guide'],
   tools:[{name:'shell',description:'Run commands',policy:'allow',mode:'loaded',supported:true,
     default:'allow',has_tool_skill:false}]},
  {id:'web_access',name:'Web Access',description:'Weather and places',group:'web',group_name:'Web',
   visibility:'loaded',readiness:'ready',installed:true,declared:true,configured:true,
   has_skill:true,skill_visibility:'loaded',default:'on',default_mode:'loaded',
   general_skills:[{skill_id:'core',title:'Skill',when_to_use:'',mode:'loaded'}], selectable_skills:['guide'],
   tools:[{name:'get_weather',description:'Forecast',policy:'allow',mode:'loaded',supported:true,
     default:'allow',has_tool_skill:true}]},
];
const data = (level = operatorLevel) => ({
  authority:{can_manage:true},
  agent_id:'a',
  revision,
  permissions:{revision:1,ability_permissions:{},tool_permissions:{}},
  capability_levels:{revision:levelsRevision,order:['operator','visitor'],levels:{operator:clone(operatorLevel),visitor:clone(visitorLevel)}},
  // The server resolves each ability's mode from the saved level.
  abilities:abilityRows().map(row => ({...row, visibility: level.ability_exposure?.[row.id] || operatorLevel.ability_exposure?.[row.id] || row.visibility})),
});
const composition = tokens => {
  // Each group's now figure follows the chart total, so the two always add up.
  const web = tokens - 1000;
  return {
    tokens, estimated:true, revision:'stamp-' + revision,
    breakdown:{system_prompt:{tokens:400},skills:{tokens:300},tools:{tokens:tokens-700}},
    prompt:{now:400,slots:[{name:'__profile__',tokens:120},{name:'system',tokens:280}]},
    groups:[
      {id:'core',name:'Core',now:600,potential:900,abilities:[
        {id:'base',name:'Base',now:600,potential:900,guidance:{now:100,potential:200},skills:[],
         tools:[{name:'shell',supported:true,schema_now:500,schema_potential:500,
           skill_now:0,skill_potential:200}]}]},
      {id:'web',name:'Web',now:web,potential:700,abilities:[
        {id:'web_access',name:'Web Access',now:web,potential:700,guidance:{now:0,potential:150},skills:[],
         tools:[{name:'get_weather',supported:true,schema_now:web,schema_potential:300,
           skill_now:0,skill_potential:250}]}]},
    ],
    sources:{
      system_prompt:[{label:'Profile',tokens:120},{label:'system',tokens:280}],
      skills:[{label:'Visible ability guidance',tokens:300}],
      tools:[{label:'shell',tokens:tokens-700}],
    },
  };
};
const request = async (url, method = 'GET', body) => {
  requests.push({url, method});
  // The effective read carries level_id as a query string.
  const path = url.split('?')[0];
  if (method === 'PUT' && /\\/slots\\//.test(path)) { newSlots.push({slot_name: decodeURIComponent(path.split('/').at(-1)), content: body.content}); return {slot: newSlots.at(-1)}; }
  if (method === 'GET') {
    if (path.endsWith('/context-composition/revision')) return {revision: 'stamp-' + revision};
    if (path.endsWith('/context-composition')) {
      compositionReads += 1;
      return clone(composition(compositionReads === 1 ? 1000 : 1400));
    }
    if (path.endsWith('/abilities/effective')) return clone(data(/level_id=visitor/.test(url) ? visitorLevel : operatorLevel));
    if (path.endsWith('/abilities')) { if (slow) { slow = false; await new Promise(done => setTimeout(done, 200)); } return clone(data()); }
    if (path.endsWith('/slots')) return {profile:'You are Ada (ada)\\nDescription: Counts things',slots:[{slot_name:'identity',content:'Be brief'},{slot_name:'system',content:'Configured prompt'}, ...newSlots]};
    if (path.endsWith('/repository-connections')) return {load_failed:true};
    if (path.endsWith('/source-control/sites')) return {load_failed:true};
    if (path.endsWith('/tool-use')) return {tools:[]};
    if (path.endsWith('/abilities/web_access/skills/core/content')) return {content:'Pack an umbrella when rain is likely.'};
    if (path.endsWith('/tools/get_weather/skill-content')) return {content:'Use the weather tool for forecasts.',
      definition:{type:'function',name:'get_weather',description:'Weather',
        parameters:{type:'object',properties:{city:{type:'string',description:'City name'}},required:['city']}}};
    throw new Error('Unexpected GET ' + url);
  }
  const capabilityLevel = path.match(/\\/capability-levels\\/([^/]+)$/);
  if (method === 'PUT' && capabilityLevel) {
    if (body.expected_revision !== levelsRevision) { const error = Error('revision changed'); error.status = 409; throw error; }
    if (capabilityLevel[1] === refuse) { refuse = ''; const error = Error('Visitor is not available'); error.status = 400; throw error; }
    levelsRevision += 1;
    if (capabilityLevel[1] === 'visitor') visitorLevel = clone(body.level); else operatorLevel = clone(body.level);
    return {capability_levels:{revision:levelsRevision,order:['operator','visitor'],levels:{operator:clone(operatorLevel),visitor:clone(visitorLevel)}}};
  }
  throw new Error('Unexpected ' + method + ' ' + url);
};
window.fixture = {
  requests,
  bump: () => { revision += 1; },
  slowMain: () => { slow = true; },
  refuse: level => { refuse = level; },
  visitor: () => clone(visitorLevel),
  elsewhere: mode => { visitorLevel = {...visitorLevel, ability_exposure:{web_access:mode}}; levelsRevision += 1; },
  reads: () => compositionReads,
  abilityReads: () => requests.filter(item => item.method === 'GET' && /\\/abilities$/.test(item.url)).length,
  ready: renderAbilities(document.getElementById('host'), request, {agentId:'a'})
    .catch(error => { window.fixture.error = String(error?.stack || error); }),
};
`;

function serve() {
  const server = http.createServer(async (req, res) => {
    const path = new URL(req.url, 'http://x').pathname;
    if (path === '/') { res.setHeader('content-type', 'text/html'); res.end(html); return; }
    if (path === '/fixture.js') { res.setHeader('content-type', 'text/javascript'); res.end(fixture); return; }
    if (!path.startsWith('/web/')) { res.statusCode = 404; res.end(); return; }
    try {
      const body = await fs.readFile(new URL('.' + path, root));
      res.setHeader('content-type', path.endsWith('.css') ? 'text/css' : 'text/javascript');
      res.end(body);
    } catch { res.statusCode = 404; res.end(); }
  });
  return new Promise(resolve => server.listen(0, '127.0.0.1', () => resolve(server)));
}

// Fail with the page's own error text instead of a bare Playwright timeout.
async function waitForChart(page, text) {
  try {
    await page.waitForFunction(value => document.body.textContent.includes(value), text);
  } catch (error) {
    const detail = await page.evaluate(() => ({
      error: window.fixture?.error || '',
      body: (document.getElementById('host')?.textContent || document.body.textContent || '').slice(0, 300),
    }));
    throw new Error(error.message + ' | ' + JSON.stringify(detail));
  }
}

test('a save repaints only the chart, not the abilities page', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await waitForChart(page, '1,000 tokens');
    const baseline = await page.evaluate(() => ({
      origin: performance.timeOrigin,
      abilityReads: window.fixture.abilityReads(),
      marker: (document.getElementById('host').dataset.marker = 'kept'),
    }));
    // The ability switch joins the draft: the row shows it, nothing is sent, and the pill counts it.
    await page.evaluate(() => document.querySelector('[data-ability-id="web_access"] input.conn-toggle').click());
    await pillShows(page, 1);
    const puts = () => page.evaluate(() => window.fixture.requests.filter(item => item.method === 'PUT').map(item => item.url));
    const after = await page.evaluate(() => ({
      abilityReads: window.fixture.abilityReads(),
      marker: document.getElementById('host').dataset.marker,
      rows: document.querySelectorAll('.spl-item[data-ability-id]').length,
      toggle: document.querySelector('[data-ability-id="web_access"] input.conn-toggle')?.checked,
      exposure: document.querySelector('.spl-item[data-ability-id="web_access"]')?.dataset.exposure,
    }));
    assert.deepEqual(await puts(), []);
    assert.equal(after.marker, 'kept', 'abilities page must not re-render');
    assert.equal(after.abilityReads, baseline.abilityReads, 'abilities data must not be re-read');
    assert.equal(after.rows, 2);
    assert.equal(after.exposure, 'off', 'ability exposure: ' + JSON.stringify(after));
    assert.equal(after.toggle, false, 'ability toggle state: ' + JSON.stringify(after));
    // The level picker sits in the same pill.
    assert.equal(await page.locator('.save-pill-level').getAttribute('aria-label'), 'Capability level to configure: Operator');
    await page.evaluate(() => { document.querySelector('.save-pill').dataset.marker = 'kept'; });
    await page.locator('.save-pill-save').click();
    await waitForChart(page, '1,400 tokens');
    assert.deepEqual(await puts(), ['/agents/a/capability-levels/operator']);
    await pillShows(page, 0);
    assert.equal(await page.locator('.save-pill[data-marker="kept"]').count(), 1, 'the pill stays through a save');
    assert.equal(await page.evaluate(() => performance.timeOrigin), baseline.origin, 'browser page must not reload');
    assert.equal(await page.evaluate(() => document.querySelector('[data-ability-id="web_access"] input.conn-toggle').checked), false);
    // Another level draws that level: the pill and a change both name it.
    await pickLevel(page, 'Visitor');
    await page.waitForFunction(() => document.querySelector('.save-pill-level')?.getAttribute('aria-label') === 'Capability level to configure: Visitor');
    await page.evaluate(() => document.querySelector('[data-ability-id="web_access"] input.conn-toggle').click());
    await pillShows(page, 1);
    await openChanges(page);
    assert.match(await page.locator('.save-pill-list').textContent(), /^Visitor: /);
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});

test('a Save refused part way lists only what is not saved, and Save again sends it', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    for (const viewport of [{width: 390, height: 844}, {width: 1280, height: 800}]) {
      const page = await browser.newPage({viewport});
      page.setDefaultTimeout(8000);
      await page.goto('http://127.0.0.1:' + server.address().port + '/');
      await waitForChart(page, '1,000 tokens');
      const toggle = () => page.evaluate(() => document.querySelector('[data-ability-id="web_access"] input.conn-toggle').click());
      const save = page.locator('.save-pill-save');
      await toggle();
      await pickLevel(page, 'Visitor');
      await page.waitForFunction(() => document.querySelector('.save-pill-level')?.getAttribute('aria-label') === 'Capability level to configure: Visitor');
      await toggle();
      await pillShows(page, 2);
      await page.evaluate(() => window.fixture.refuse('visitor'));
      await save.click();
      await saysResult(page, 'Visitor is not available');
      assert.equal(await pillCount(page), 1);
      await openChanges(page);
      assert.match(await page.locator('.save-pill-list').textContent(), /^Visitor: /);
      const box = await page.locator('.save-pill').boundingBox();
      assert.ok(box.x >= 0 && box.x + box.width <= viewport.width, 'the pill fits: ' + JSON.stringify(box));
      await save.click();
      await pillShows(page, 0);
      assert.ok((await page.evaluate(() => window.fixture.visitor())).ability_exposure.web_access);
      assert.match(await page.locator('.v3-ability-status').textContent(), /^Saved\./);
      // Someone else changes the same item while this change waits: it is not sent, and the pill says so.
      await toggle();
      await pillShows(page, 1);
      await page.evaluate(() => window.fixture.elsewhere('on_request'));
      await save.click();
      await saysResult(page, 'Someone else changed');
      assert.equal(await page.evaluate(() => window.fixture.visitor().ability_exposure.web_access), 'on_request');
      await openChanges(page);
      assert.match(await page.locator('.save-pill-list').textContent(), /changed by someone else meanwhile, now: on request/);
      assert.match(await page.locator('.v3-ability-status').textContent(), /^Saved, except/);
      const held = await page.locator('.save-pill-popover:not([inert])').boundingBox();
      assert.ok(held.x >= 0 && held.x + held.width <= viewport.width, 'the pill fits: ' + JSON.stringify(held));
      if (process.env.SHOT_DIR) await page.screenshot({path: process.env.SHOT_DIR + '/held-' + viewport.width + '.png'});
      await page.locator('.save-pill-undo').click();
      await pillShows(page, 0);
      // Found by a re-read instead: the switch shows the present value, and one press chooses again.
      const checked = () => page.evaluate(() => document.querySelector('[data-ability-id="web_access"] input.conn-toggle').checked);
      await toggle();
      await pillShows(page, 1);
      assert.equal(await checked(), false);
      await page.evaluate(() => { window.fixture.elsewhere('loaded'); window.fixture.slowMain(); });
      await pickLevel(page, 'Operator');
      await pickLevel(page, 'Visitor');
      await saysResult(page, 'Someone else changed');
      assert.equal(await checked(), true, 'the present value');
      await toggle();
      await page.waitForFunction(() => !document.querySelector('.save-pill-result')?.textContent);
      await save.click();
      await pillShows(page, 0);
      assert.equal(await page.evaluate(() => window.fixture.visitor().ability_exposure.web_access), 'off');
      await page.close();
    }
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});

test('an ability page takes the back press before its group page', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await waitForChart(page, '1,000 tokens');
    // app.js answers a popstate through consumeBack, so calling it is the same press.
    const pressed = await page.evaluate(async () => {
      const {consumeBack} = await import('/web/shell/history-back.js');
      // An ability's page is pushed onto its group's page, so the group opens first.
      const openGroupOf = async id => {
        const link = document.querySelector('.spl-row[data-register-link="' + id + '"]');
        const group = link.closest('[data-register-section]').dataset.registerSection;
        document.querySelector('.spl-row[data-register-for="' + group + '"]').click();
        await new Promise(resolve => setTimeout(resolve, 300));
        return link;
      };
      const row = await openGroupOf('web_access');
      row.click();
      const opened = !!document.querySelector('.spl-detail .ab-page[data-ability-id="web_access"]');
      const first = consumeBack();
      const closed = !document.querySelector('.ab-page[data-ability-id="web_access"]');
      const listBack = row.getClientRects().length > 0;
      const second = consumeBack();
      return {opened, first, closed, listBack, second};
    });
    assert.equal(pressed.opened, true, 'the row pushes the ability page');
    assert.equal(pressed.first, true, 'the ability page claims the press');
    assert.equal(pressed.closed, true, 'one press closes the ability page');
    assert.equal(pressed.listBack, true, 'the ability list is shown again');
    assert.equal(pressed.second, false, 'no claim is left behind for the group page');
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});

test('a new prompt waits for Save, and its name must be free', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    for (const width of [360, 1200]) {
      const page = await browser.newPage({viewport: {width, height: 900}});
      page.setDefaultTimeout(8000);
      await page.goto('http://127.0.0.1:' + server.address().port + '/');
      await waitForChart(page, '1,000 tokens');
      const add = page.getByRole('button', {name: 'New prompt slot'}), problem = page.locator('.ab-prompt-problem');
      await page.locator('[data-register-for="prompts"]').click();
      await page.waitForTimeout(400);
      assert.equal(await page.locator('.ab-register:visible, .v3-runtime-card:visible').count(), 1, 'the prompts take the place of the other cards');
      const rows = await page.locator('.ab-prompts > .list-row').evaluateAll(all => all.map(row => {
        const box = row.getBoundingClientRect(), left = css => row.querySelector(css).getBoundingClientRect().left;
        return {height: Math.round(box.height), icon: Math.round(left('.ab-row-icon')), name: Math.round(left('.list-title')), text: Math.round(left('.list-hint'))};
      }));
      assert.equal(new Set(rows.map(row => JSON.stringify({...row, height: 0}))).size, 1, JSON.stringify(rows));
      assert.ok(Math.max(...rows.map(row => row.height)) - Math.min(...rows.map(row => row.height)) <= 1, JSON.stringify(rows));
      assert.equal(rows[0].name, rows[0].text, 'the text stands under the name');
      assert.match(await page.locator('.ab-prompts > *').first().textContent(), /^New prompt slot/);
      await add.click();
      await page.getByLabel('Name').fill('system');
      await page.getByLabel('Prompt', {exact: false}).last().fill('Think in seasons.');
      await page.getByRole('button', {name: 'Add prompt'}).click();
      assert.match(await problem.textContent(), /already has a prompt named system/);
      await page.getByLabel('Name').fill('seasons');
      await page.getByRole('button', {name: 'Add prompt'}).click();
      await pillShows(page, 1);
      assert.match(await page.locator('.prompt-item[data-prompt-slot="seasons"]').textContent(), /Not saved yet/);
      const puts = () => page.evaluate(() => window.fixture.requests.filter(item => item.method === 'PUT').map(item => item.url));
      assert.deepEqual(await puts(), []);
      await page.locator('.save-pill-save').click();
      await pillShows(page, 0);
      assert.deepEqual(await puts(), ['/agents/a/slots/seasons']);
      assert.equal(await page.evaluate(() => document.documentElement.scrollWidth > innerWidth), false);
      await page.close();
    }
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});

test('a repaint waits while the chart is focused, then catches up', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await waitForChart(page, '1,000 tokens');
    await page.evaluate(() => {
      document.querySelector('[data-context-composition-chart]').focus();
      document.dispatchEvent(new Event('visibilitychange'));
    });
    await page.waitForTimeout(350);
    assert.equal(await page.evaluate(() => document.body.textContent.includes('1,000 tokens')), true,
      'the focused chart must keep its current bars');
    await page.evaluate(() => document.querySelector('[data-context-composition-chart]').blur());
    await waitForChart(page, '1,400 tokens');
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});

test('a revision poll re-reads the estimate only when the stamp moves', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await waitForChart(page, '1,000 tokens');
    // Two poll ticks with an unchanged stamp must not re-read the estimate.
    await page.waitForTimeout(2600);
    assert.equal(await page.evaluate(() => window.fixture.reads()), 1);
    // A moved stamp is re-read once, and the following ticks stay quiet.
    await page.evaluate(() => window.fixture.bump());
    await waitForChart(page, '1,400 tokens');
    await page.waitForTimeout(2200);
    assert.equal(await page.evaluate(() => window.fixture.reads()), 2);
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});

test('the chart heads the page as a pie, turns into bars, and follows the open group', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    for (const width of [360, 1200]) {
      const page = await browser.newPage({viewport: {width, height: 900}});
      page.setDefaultTimeout(8000);
      await page.goto('http://127.0.0.1:' + server.address().port + '/');
      await waitForChart(page, '1,000 tokens');
      const legend = page.locator('.agent-context-composition-panel');
      const panel = page.locator('.context-chart-bars .ac-model-analytics-panel');
      const box = await page.evaluate(() => {
        const at = css => document.querySelector(css).getBoundingClientRect();
        return {chart: at('.agent-context-composition'), disc: at('.agent-context-composition-chart'), panel: at('.agent-context-composition-panel'), list: at('.ab-register'), search: at('.page-search'), over: document.documentElement.scrollWidth > innerWidth};
      });
      assert.ok(box.chart.bottom <= box.search.top && box.search.bottom <= box.list.top, 'the chart, the search, then the prompts');
      assert.equal(await page.locator('.card .page-search').count(), 0, 'the search stands on the page');
      assert.equal(box.chart.height, 298);
      assert.equal(box.over, false);
      assert.ok(box.panel.right <= box.disc.left || box.panel.bottom <= box.disc.top + 4, 'the legend stands beside the pie or above it, not over it');
      assert.ok(Math.abs(box.disc.bottom - box.chart.bottom) < 1, 'the pie reaches the bottom of the chart');
      assert.equal(box.disc.height, width < 500 ? 260 : 298);
      assert.match(await legend.textContent(), /Sent with every request\s*Prompt/);
      // Pointing at the ring gives one source its own figures in the panel.
      await page.mouse.move(box.disc.left + box.disc.width / 2 + 4, box.disc.top + 8);
      assert.match(await legend.locator('[data-context-composition-tip]').textContent(), /^\d+ tokens \d+%/);
      await page.mouse.move(2, 2);
      // The More menu turns it into bars, and the page keeps the choice when it draws itself again.
      await page.getByRole('button', {name: 'More chart options'}).click();
      await page.getByRole('radio', {name: 'Bars'}).click();
      await page.keyboard.press('Escape');
      assert.equal(await page.locator('.agent-context-composition').isVisible(), false);
      assert.match(await panel.textContent(), /Sent with every request.*Prompt400.*Skills100.*Tools500/);
      // The bars stand in the list's order: Prompts, then Core; Web sends nothing.
      const bars = await page.locator('.context-chart-bars .ac-model-analytics-hover-layer').boundingBox();
      await page.mouse.click(bars.x + bars.width * 0.25, bars.y + 200);
      assert.match(await panel.textContent(), /^400 tokens 40% of allPromptsPrompt400$/);
      await page.keyboard.press('Escape');
      assert.match(await panel.textContent(), /^1,000 tokens/);
      await page.locator('.spl-row[data-register-for="g-core"]').click();
      await page.waitForFunction(() => /^600 tokens 60% of allCore/.test(document.querySelector('.context-chart-bars .ac-model-analytics-panel').textContent));
      await page.close();
    }
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});

// Every level of the page carries its share of the configured total: the group and
// ability rows, the skills and the tools each show what they add now.
test('each row carries its token share and the groups add up to the chart', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await waitForChart(page, '1,000 tokens');
    const figures = await page.evaluate(() => {
      const text = key => (document.querySelector('[data-token-for="' + key + '"]')?.textContent || '')
        .replace(/\s+/g, ' ').trim();
      return {
        core: text('group:core'), web: text('group:web'),
        base: text('ability:base'), webAccess: text('ability:web_access'),
        prompts: text('prompts'), base_prompt: text('slot:__profile__'), prompt: text('slot:system'),
        groupNow: [...document.querySelectorAll('[data-token-for^="group:"]')].map(node =>
          Number((node.textContent || '0').split('/')[0].replace(/[^0-9]/g, ''))),
        promptNow: ['slot:__profile__', 'slot:system'].reduce((sum, key) => sum + Number(text(key).replace(/[^0-9]/g, '') || 0), 0),
      };
    });
    assert.equal(figures.core, '600');
    assert.equal(figures.web, '', 'nothing loaded shows no number');
    assert.equal(figures.base, '600');
    assert.equal(figures.webAccess, '');
    assert.deepEqual([figures.prompts, figures.base_prompt, figures.prompt], ['400', '120', '280']);
    assert.equal(
      figures.groupNow.reduce((sum, value) => sum + value, 0) + figures.promptNow,
      1000,
      'the group figures and the prompt share make the chart total: ' + JSON.stringify(figures),
    );
    const rows = await page.evaluate(async () => {
      const link = document.querySelector('.spl-row[data-register-link="web_access"]');
      const group = link.closest('[data-register-section]').dataset.registerSection;
      document.querySelector('.spl-row[data-register-for="' + group + '"]').click();
      await new Promise(resolve => setTimeout(resolve, 300));
      link.click();
      await new Promise(resolve => setTimeout(resolve, 50));
      const text = key => (document.querySelector('[data-token-for="' + key + '"]')?.textContent || '')
        .replace(/\s+/g, ' ').trim();
      return {tool: text('tool:web_access:get_weather'), skill: text('skill:web_access:core')};
    });
    assert.equal(rows.tool, '', 'the tool sends nothing while it is off');
    assert.equal(rows.skill, '', 'and neither does the skill');
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});

// The ability page is pushed onto its group's page, and a click on a tool row opens its skill
// (in the shared editor, read-only) and its parameters under the row.
test("a tool row opens its skill, parameters and definition under it", async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    const page = await browser.newPage();
    page.setDefaultTimeout(8000);
    await page.goto('http://127.0.0.1:' + server.address().port + '/');
    await waitForChart(page, '1,000 tokens');
    const result = await page.evaluate(async () => {
      // An ability's page is pushed onto its group's page, so the group opens first.
      const openGroupOf = async id => {
        const link = document.querySelector('.spl-row[data-register-link="' + id + '"]');
        const group = link.closest('[data-register-section]').dataset.registerSection;
        document.querySelector('.spl-row[data-register-for="' + group + '"]').click();
        await new Promise(resolve => setTimeout(resolve, 300));
        return link;
      };
      (await openGroupOf('web_access')).click();
      const host = document.querySelector('.spl-detail .ab-page[data-ability-id="web_access"]');
      const shell = !!host;
      const link = host.querySelector('.ac-tool-row');
      link.querySelector('.ac-tool-name').click();
      const band = () => document.querySelector('.ab-row-band:not([hidden]):not(.ab-prompt-form)');
      for (let i = 0; i < 60 && !(band()?.querySelector('.rte-doc')?.innerText || '').trim(); i += 1) {
        await new Promise(resolve => setTimeout(resolve, 25));
      }
      const opened = {bands: document.querySelectorAll('.ab-row-band:not([hidden]):not(.ab-prompt-form)').length,
        text: band()?.querySelector('.rte-doc')?.innerText || '',
        params: band()?.querySelector('.ab-param-list')?.innerText || '',
        raw: band()?.querySelector('.ab-raw-definition')?.textContent || '',
        editable: band()?.querySelector('.rte-doc')?.isContentEditable,
        expanded: link.getAttribute('aria-expanded')};
      link.querySelector('.list-hint').click();
      return {...opened, shell, after: document.querySelectorAll('.ab-row-band:not([hidden]):not(.ab-prompt-form)').length};
    });
    assert.equal(result.shell, true, 'the ability page is pushed under the group page');
    assert.equal(result.bands, 1, 'one editor opens under the clicked tool row: ' + JSON.stringify(result));
    assert.equal(result.text, 'Use the weather tool for forecasts.');
    assert.match(result.params, /city[\s\S]*string · required[\s\S]*City name/);
    assert.equal(JSON.parse(result.raw).name, 'get_weather', 'the definition sent to the model is shown as JSON');
    assert.equal(result.editable, false, 'a read view: tool skills are edited on the Ability Configuration page');
    assert.equal(result.expanded, 'true');
    assert.equal(result.after, 0, 'a second click anywhere on the row closes it');
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});

// The profile is made from the agent's own fields: it leads the prompts and links to where they are edited.
test('the prompts start with the profile, which links to its fields', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    for (const viewport of [{width: 390, height: 844}, {width: 1280, height: 800}]) {
      const page = await browser.newPage({viewport});
      page.setDefaultTimeout(8000);
      await page.goto('http://127.0.0.1:' + server.address().port + '/');
      await waitForChart(page, '1,000 tokens');
      await page.click('.spl-row[data-register-for="prompts"]');
      await page.waitForSelector('.prompt-item');
      assert.deepEqual(await page.$$eval('.prompt-item .list-title', names => names.map(name => name.textContent)),
        ['Profile', 'Main instructions', 'system']);
      assert.equal((await page.textContent('[data-token-for="slot:__profile__"]')).trim(), '120');
      await page.click('.prompt-item');
      const link = page.locator('.ab-row-band a', {hasText: 'Dashboard, Profile'});
      await link.waitFor();
      assert.equal(await link.getAttribute('href'), '/agent/a/dashboard');
      assert.match(await page.textContent('.ab-row-band:not([hidden])'), /You are Ada \(ada\)\s*Description: Counts things/);
      const box = await link.boundingBox();
      assert.ok(box.x >= 0 && box.x + box.width <= viewport.width, JSON.stringify(box));
      if (process.env.SHOT_DIR) await page.screenshot({path: process.env.SHOT_DIR + '/profile-' + viewport.width + '.png'});
      await page.close();
    }
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});

test('the search finds a skill by its text, read only once somebody searches', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    for (const width of [390, 1200]) {
      const page = await browser.newPage({viewport: {width, height: 900}});
      page.setDefaultTimeout(8000);
      await page.goto('http://127.0.0.1:' + server.address().port + '/');
      await waitForChart(page, '1,000 tokens');
      const reads = () => page.evaluate(() => window.fixture.requests.filter(item => /\/skills\/[^/]+\/content$/.test(item.url)).length);
      assert.equal(await reads(), 0, 'no skill text before a search');
      const field = page.locator('.page-search input');
      await field.fill('umbrella');
      const found = page.locator('.page-search-matches .ability-skill-row');
      await found.waitFor();
      assert.equal(await found.count(), 1);
      const after = await reads();
      await field.fill('umbrell');
      assert.equal(await reads(), after, 'each text is read once');
      await page.close();
    }
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});
