import test from 'node:test';
import assert from 'node:assert/strict';
import { batchedUsage } from './v3-adapter.js';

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

test('a failed batch leaves every row without figures', async () => {
  const fetch = batchedUsage(async () => { throw new Error('502'); });
  assert.deepEqual(await Promise.all([fetch({ model: 'm1' }), fetch({ model: 'm2' })]), [null, null]);
});
