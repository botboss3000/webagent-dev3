import test from 'node:test';
import assert from 'node:assert/strict';
import { batchedUsage, createModelAdapter } from './v3-adapter.js';
import { createMyModelsAdapter } from './my-models-adapter.js';

test('rows asked for together share one totals request, answers in row order', async () => {
  const queries = [];
  const fetch = batchedUsage(async query => {
    queries.push(query);
    return { results: JSON.parse(query.get('items')).map(item => ({ model: item.model })) };
  }, { agent_id: 'a1' });
  const rows = await Promise.all(['m1', 'm2', 'm3'].map(model => fetch({ model, entry_id: 'e-' + model, include_unassigned: model === 'm1' })));
  assert.equal(queries.length, 1);
  assert.equal(queries[0].get('agent_id'), 'a1');
  assert.deepEqual(JSON.parse(queries[0].get('items'))[0], { entry_id: 'e-m1', model: 'm1', include_unassigned: true });
  assert.deepEqual(rows.map(row => row.model), ['m1', 'm2', 'm3']);
});

test('the agent health poll reads fresh health without changing the catalog or draft', async () => {
  const catalog = {revision:3,entries:{},connections:{},platform_sources:{},agent_models:{a1:{agent_id:'a1',owner_id:'admin',entry_ids:[],roles:{},revision:1}}};
  const draft = {agent_id:'a1',revision:2,published_revision:1,unpublished:false,stale:false,problems:[],models:{},
    draft:{roster:structuredClone(catalog.agent_models.a1),compaction:{}}};
  const health = {e1:{active:false,reason:'quota_exhausted',checking:false},e2:{active:true,reason:null,checking:false}};
  const seen = {drafts:0, requests:[]};
  let catalogReads = 0;
  const models = createModelAdapter(async (url) => {
    seen.requests.push(url);
    if (url === '/models/catalog?agent_id=a1') {
      catalogReads++;
      // The second read is the poll: the server has a newer revision and fresh health.
      return catalogReads === 1
        ? {catalog:structuredClone(catalog),can_manage:true,caller_id:'admin'}
        : {catalog:{...structuredClone(catalog),revision:4},can_manage:true,caller_id:'admin',health};
    }
    if (url.endsWith('/model-draft')) return structuredClone(draft);
    throw Error('Unexpected request ' + url);
  }, 'a1', undefined, {onDraft: () => { seen.drafts++; }});
  await models.ready();
  assert.equal(seen.drafts, 1);
  const before = structuredClone(models.draft.view());
  const rows = await models.adapter.refreshHealth();
  assert.deepEqual(rows, [{entry_id:'e1',health:health.e1},{entry_id:'e2',health:health.e2}]);
  // The poll leaves the adapter's catalog revision, state and draft as they were.
  assert.equal(models.state().catalog.revision, 3);
  assert.equal(models.state().health, undefined);
  assert.deepEqual(models.draft.view(), before);
  assert.equal(seen.drafts, 1);
  assert.equal(seen.requests.filter(url => url.endsWith('/model-draft')).length, 1);
});

test('the My models health poll does not advance the revision a later save sends', async () => {
  const base = {
    owner_id: 'alice', revision: 7,
    connections: { c1: { id: 'c1', owner_id: 'alice', transport: 'deepseek', credential_ref: '', allowed_agents: [], revision: 1, revoked: false } },
    entries: { e1: { id: 'e1', owner_id: 'alice', connection_id: 'c1', upstream_model: 'deepseek-flash', display_name: 'Mine', capabilities: ['text'], allowed_agents: [], revision: 1 } },
    stored_credentials: ['c1'],
    health: { e1: { active: false, reason: 'quota_exhausted', checking: true, can_clear: true } },
  };
  const seen = { reloads: 0, puts: [] };
  let reads = 0;
  const { adapter } = createMyModelsAdapter(async (url, method, body) => {
    if (url === '/models/providers') return { providers: [{ provider: 'deepseek', name: 'DeepSeek', base_url: 'https://api.deepseek.com', validated: true, models: [] }] };
    if (url === '/models/me/models' && (method || 'GET') === 'GET') {
      reads++;
      // The second read is the poll: another tab added e2 and the server revision moved on.
      return reads === 1 ? structuredClone(base)
        : { ...structuredClone(base), revision: 8, entries: { ...structuredClone(base.entries),
            e2: { id: 'e2', owner_id: 'alice', connection_id: 'c2', upstream_model: 'deepseek-v4-pro', display_name: 'Other tab', capabilities: ['text'], allowed_agents: [], revision: 1 } },
            health: { e1: { active: true, reason: null, checking: false, can_clear: true } } };
    }
    if (url === '/models/me/models' && method === 'PUT') {
      seen.puts.push(body);
      throw Object.assign(Error('stale'), { status: 409 });
    }
    if (url === '/models/me/models') return structuredClone(base);
    if (url.includes('/key')) return {};
    throw Error('Unexpected request ' + (method || 'GET') + ' ' + url);
  }, { onReloaded: () => { seen.reloads++; } });

  const loaded = await adapter.loadConfig();
  assert.deepEqual(loaded.roster.map(row => row.entry_id), ['e1']);
  assert.equal(seen.reloads, 0);
  const rows = await adapter.refreshHealth();
  assert.deepEqual(rows, [{ entry_id: 'e1', health: { active: true, reason: null, checking: false, can_clear: true } }]);
  assert.equal(seen.reloads, 0, 'the poll does not reload the page');
  // Refresh leaves the rows and revision the adapter loaded; a save sends revision 7.
  const roster = loaded.roster.map(row => ({ ...row, display_name: 'Renamed' }));
  await assert.rejects(adapter.saveRoster({ providers: roster }), /changed somewhere else/);
  assert.ok(seen.puts.length === 1, 'one save attempt');
  assert.equal(seen.puts[0].revision, 7, 'the save carries the revision from loadConfig, not the poll');
  assert.ok(!('e2' in seen.puts[0].entries), 'the stale row set does not include the other tab');
});

test('a failed batch leaves every row without figures', async () => {
  const fetch = batchedUsage(async () => { throw new Error('502'); });
  assert.deepEqual(await Promise.all([fetch({ model: 'm1' }), fetch({ model: 'm2' })]), [null, null]);
});

test('more than 30 rows go in requests of 30, one after another', async () => {
  let open = 0, most = 0;
  const sizes = [];
  const fetch = batchedUsage(async query => {
    open++; most = Math.max(most, open);
    const items = JSON.parse(query.get('items'));
    sizes.push(items.length);
    await new Promise(r => setTimeout(r, 5));
    open--;
    return { results: items.map(item => item.model) };
  });
  const models = Array.from({ length: 65 }, (_, i) => 'm' + i);
  const rows = await Promise.all(models.map(model => fetch({ model })));
  assert.deepEqual(sizes, [30, 30, 5]);
  assert.equal(most, 1);
  assert.deepEqual(rows, models);
});
