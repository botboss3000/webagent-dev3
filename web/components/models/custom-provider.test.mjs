import test from 'node:test';
import assert from 'node:assert/strict';
import { createMyModelsAdapter } from './my-models-adapter.js';
import { requireAddress } from './provider-presets.js';

// A provider of the person's own through the My models adapter: what each request says of its address.
test('the address and format go with the key, and a new key alone leaves them out', async () => {
  const sent = [];
  let models = { owner_id: 'me', revision: 1, connections: {}, entries: {}, stored_credentials: [], custom: {} };
  const { adapter } = createMyModelsAdapter(async (path, method = 'GET', body) => {
    sent.push([method, path, body]);
    if (path === '/models/providers') return { providers: [] };
    if (path === '/models/me/models' && method === 'PUT') models = { ...models, ...body };
    return structuredClone(models);
  });
  const custom = { base_url: 'https://llm.example.com/v1', api_style: 'openai' };
  await adapter.loadConfig();
  await adapter.fetchModels({ provider: 'custom', api_key: 'fixture-one', ...custom });
  assert.deepEqual(sent.at(-1), ['POST', '/models/discovery', { provider: 'custom', api_key: 'fixture-one', custom }]);
  const row = { provider: 'custom', model: 'own-model', api_key: 'fixture-one', ...custom };
  await adapter.saveRoster({ providers: [row] });
  const key = () => sent.filter(([, path]) => path.endsWith('/key')).at(-1)[2];
  assert.deepEqual(key(), { api_key: 'fixture-one', custom });
  // Once saved, the server names the address and whether it was tested; another viewer gets neither.
  models.custom = { [row.connection_id]: { ...custom, untested: true } };
  const [saved] = (await adapter.loadConfig()).roster;
  assert.deepEqual([saved.base_url, saved.api_style, saved.untested], [custom.base_url, 'openai', true]);
  models.custom = {};
  const [bare] = (await adapter.loadConfig()).roster;
  await adapter.saveRoster({ providers: [{ ...bare, api_key: 'fixture-two' }] });
  assert.deepEqual(key(), { api_key: 'fixture-two' });
  // Other providers never send an address.
  await adapter.fetchModels({ provider: 'openrouter', api_key: 'fixture-one', base_url: 'https://openrouter.ai/api/v1' });
  assert.deepEqual(sent.at(-1)[2], { provider: 'openrouter', api_key: 'fixture-one' });
});

test('an address the server would refuse is refused before the model is saved', async () => {
  const row = base_url => ({ provider: 'custom', api_style: 'openai', model: 'own-model', api_key: 'fixture-one', base_url });
  for (const good of ['https://llm.example.com/v1', 'https://llm.example.com:8443/v1']) requireAddress(row(good));
  for (const bad of ['', 'llm.example.com/v1', 'http://llm.example.com/v1', 'https://8.8.8.8/v1', 'https://2130706433/v1',
    'https://[::1]/v1', 'https://localhost/v1', 'https://printer.local/v1', 'https://llm.example.com/v1?a=b']) {
    assert.throws(() => requireAddress(row(bad)), /public HTTPS/, bad);
  }
  const writes = [];
  const { adapter } = createMyModelsAdapter(async (path, method = 'GET') => {
    if (method !== 'GET') writes.push(path);
    return path === '/models/providers' ? { providers: [] } : { owner_id: 'me', revision: 1, connections: {}, entries: {} };
  });
  await adapter.loadConfig();
  await assert.rejects(adapter.saveRoster({ providers: [row('https://10.0.0.1/v1')] }), /public HTTPS/);
  assert.deepEqual(writes, []);
});
