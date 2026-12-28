// Catalog entries with no working code (for example a shop that cannot be signed in to)
// read "Not available yet" and cannot be switched on; one already on can still be
// switched off. The real page module runs; only the backend responses are fixtures.
import test from 'node:test';
import {brand} from '../../../shared-assets/brand/brand.js';
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';
import http from 'node:http';

const root = new URL('../../../../', import.meta.url);

const html = `<!doctype html><html><body><div id="host"></div><script type="module" src="/fixture.js"></script></body></html>`;

const fixture = `
import {renderAbilities} from '/web/pages/agent/abilities/page.js';

const clone = value => structuredClone(value);
let revision = 1;
let levelsRevision = 1;
let operatorLevel = {name:'Operator'};
let compositionReads = 0;
const requests = [];
const abilityRows = () => [
  {id:'base',name:'Base',description:'Core tools and loaders',group:'core',group_name:'Core',
   visibility:'loaded',readiness:'ready',installed:true,declared:true,configured:true,
   has_skill:true,skill_visibility:'loaded',default:'on',default_mode:'loaded',
   general_skills:[{skill_id:'core',title:'Skill',when_to_use:'',mode:'loaded'}],
   tools:[{name:'shell',description:'Run commands',policy:'allow',mode:'loaded',supported:true,
     default:'allow',has_tool_skill:false}]},
  {id:'web_access',name:'Web Access',description:'Weather and places',group:'web',group_name:'Web',
   visibility:'loaded',readiness:'ready',installed:true,declared:true,configured:true,
   has_skill:true,skill_visibility:'loaded',default:'on',default_mode:'loaded',
   general_skills:[{skill_id:'core',title:'Skill',when_to_use:'',mode:'loaded'}],
   tools:[{name:'get_weather',description:'Forecast',policy:'allow',mode:'loaded',supported:true,
     default:'allow',has_tool_skill:true}]},
  {id:'shopify',name:'Shopify',description:'Store, product and order management.',group:'Commerce',
   group_name:'Commerce',visibility:'off',readiness:'pending',installed:false,declared:true,configured:false,
   has_skill:false,default:'off',general_skills:[],migration_note:'Catalog metadata only.',
   tools:[{name:'shopify_list_products',description:'',policy:'allow',mode:'on_request',supported:false,
     default:'allow',has_tool_skill:false}]},
  {id:'slack',name:'Slack',description:'Send messages and read channels via Slack.',group:'Commerce',
   group_name:'Commerce',visibility:'loaded',readiness:'placeholder',installed:false,declared:true,
   configured:false,has_skill:false,default:'off',general_skills:[],tools:[]},
  {id:'boot_orphan_resume',name:'Resume Runs at Startup',description:'Resume interrupted runs.',group:'System',
   group_name:'System',kind:'service',visibility:'loaded',readiness:'pending',installed:false,declared:true,
   configured:false,has_skill:false,default:'on',general_skills:[],tools:[]},
];
const data = () => ({
  authority:{can_manage:true},
  agent_id:'a',
  revision,
  permissions:{revision:1,ability_permissions:{},tool_permissions:{}},
  capability_levels:{revision:levelsRevision,order:['operator'],levels:{operator:clone(operatorLevel)}},
  abilities:abilityRows(),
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
  if (method === 'GET') {
    if (path.endsWith('/context-composition/revision')) return {revision: 'stamp-' + revision};
    if (path.endsWith('/context-composition')) {
      compositionReads += 1;
      return clone(composition(compositionReads === 1 ? 1000 : 1400));
    }
    if (path.endsWith('/abilities/effective')) return clone(data());
    if (path.endsWith('/abilities')) return clone(data());
    if (path.endsWith('/slots')) return {profile:'You are Ada (ada)\\nDescription: Counts things',slots:[{slot_name:'identity',content:'Be brief'},{slot_name:'system',content:'Configured prompt'}]};
    if (path.endsWith('/repository-connections')) return {load_failed:true};
    if (path.endsWith('/source-control/sites')) return {load_failed:true};
    if (path.endsWith('/tools/get_weather/skill-content')) return {content:'Use the weather tool for forecasts.',
      definition:{type:'function',name:'get_weather',description:'Weather',
        parameters:{type:'object',properties:{city:{type:'string',description:'City name'}},required:['city']}}};
    throw new Error('Unexpected GET ' + url);
  }
  const capabilityLevel = path.match(/\\/capability-levels\\/([^/]+)$/);
  if (method === 'PUT' && capabilityLevel) {
    if (body.expected_revision !== levelsRevision) { const error = Error('revision changed'); error.status = 409; throw error; }
    levelsRevision += 1;
    operatorLevel = clone(body.level);
    return {capability_levels:{revision:levelsRevision,order:['operator'],levels:{operator:clone(operatorLevel)}}};
  }
  throw new Error('Unexpected ' + method + ' ' + url);
};
window.fixture = {
  requests,
  bump: () => { revision += 1; },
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

test('an entry with no working code reads Not available yet and cannot be switched on', async () => {
  const server = await serve();
  let browser;
  try {
    const {chromium} = await import(process.env.PLAYWRIGHT_MODULE || 'playwright');
    browser = await chromium.launch({executablePath: process.env.CHROMIUM_PATH || '/snap/bin/chromium', headless: true, args: ['--no-sandbox']});
    for (const width of [390, 1280]) {
      const page = await browser.newPage({viewport: {width, height: 900}});
      page.setDefaultTimeout(8000);
      await page.goto('http://127.0.0.1:' + server.address().port + '/');
      await waitForChart(page, '1,000 tokens');
      const seen = await page.evaluate(async () => {
        const row = id => document.querySelector('.spl-item[data-ability-id="' + id + '"]');
        const toggle = id => row(id)?.querySelector('input.conn-toggle');
        const link = document.querySelector('.spl-row[data-register-link="shopify"]');
        const group = link.closest('[data-register-section]').dataset.registerSection;
        document.querySelector('.spl-row[data-register-for="' + group + '"]').click();
        await new Promise(resolve => setTimeout(resolve, 300));
        const before = window.fixture.requests.filter(item => item.method === 'PUT').length;
        toggle('shopify').click();
        await new Promise(resolve => setTimeout(resolve, 100));
        const after = window.fixture.requests.filter(item => item.method === 'PUT').length;
        // Read the list before an entry page replaces it.
        const list = {
          shopify: row('shopify')?.textContent || '',
          slack: row('slack')?.textContent || '',
          working: row('web_access')?.textContent || '',
          system: row('boot_orphan_resume')?.textContent || '',
          systemDisabled: toggle('boot_orphan_resume')?.disabled,
          shopifyDisabled: toggle('shopify')?.disabled,
          slackDisabled: toggle('slack')?.disabled,
          workingDisabled: toggle('web_access')?.disabled,
          title: link.title,
        };
        // The entry that is on says what switching it off means; then back to the list.
        const slackLink = document.querySelector('.spl-row[data-register-link="slack"]');
        slackLink.click();
        const slackNote = document.querySelector('.spl-detail .ab-page[data-ability-id="slack"]')?.textContent || '';
        const {consumeBack} = await import('/web/shell/history-back.js');
        consumeBack();
        link.click();
        const page = document.querySelector('.spl-detail .ab-page[data-ability-id="shopify"]');
        return {
          ...list,
          puts: after - before,
          note: page?.textContent || '',
          slackNote,
        };
      });
      assert.match(seen.shopify, /Not available yet: Store, product and order management\./, JSON.stringify(seen));
      assert.match(seen.slack, /Not available yet/);
      assert.doesNotMatch(seen.working, /Not available yet/);
      assert.match(seen.system, /Marked as unfinished: Resume interrupted runs\./, 'a System entry the engine runs says only that it is marked, and keeps its description');
      assert.doesNotMatch(seen.system, /Not available yet/);
      assert.equal(seen.systemDisabled, false);
      assert.equal(seen.shopifyDisabled, true, 'an off entry with no code cannot be switched on');
      assert.equal(seen.slackDisabled, false, 'an entry already on can still be switched off');
      assert.equal(seen.workingDisabled, false);
      assert.equal(seen.puts, 0, 'clicking the locked switch saves nothing');
      assert.match(seen.note, new RegExp(`Not available yet: ${brand.name} cannot use this yet`));
      assert.doesNotMatch(seen.note, /Catalog metadata only/);
      assert.match(seen.slackNote, /switched off, it cannot be switched on again until it is available/);
      assert.equal(seen.title, '', 'the row itself says so; it has no hover text');
      await page.close();
    }
  } finally {
    await browser?.close();
    await new Promise(resolve => server.close(resolve));
  }
});
