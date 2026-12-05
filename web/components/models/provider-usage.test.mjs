import test from 'node:test';
import assert from 'node:assert/strict';
import { providerRows, recentTokens, entryModel } from './provider-usage.js';

test('one row per bridge route the models use, then one per other provider', () => {
  const limits = { status: 'ok', windows: [{ name: '5h', used_percent: 21 }] };
  const clients = [{ id: 'c1', name: 'Sidekick', routes: [{ id: 'claude', provider: 'claude_bridge', limits },
    { id: 'codex', provider: 'codex_bridge', limits: null }] }];
  const models = [
    entryModel({ id: 'm1', transport: 'claude_bridge', upstream_model: 'opus', display_name: 'Opus', bridge_client: 'c1', bridge_route: 'claude' }),
    entryModel({ id: 'm2', transport: 'codex_bridge', upstream_model: 'luna', bridge_clients: ['c1'], bridge_route: 'codex' }),
    entryModel({ id: 'm3', transport: 'codex_bridge', upstream_model: 'terra', bridge_clients: ['c1'], bridge_route: 'codex' }),
    entryModel({ id: 'm4', transport: 'deepseek', upstream_model: 'chat' }),
    entryModel({ id: 'm5', transport: 'grok_bridge', upstream_model: 'g', bridge_clients: ['elsewhere'] }),
  ];
  const rows = providerRows(models, clients);
  assert.deepEqual(rows.map((r) => [r.title, r.subtitle, r.models.length]), [
    ['Claude Code', 'Sidekick · route claude', 1], ['Codex', 'Sidekick · route codex', 2],
    ['DeepSeek', undefined, 1], ['Grok', 'Paired computer not shown here', 1]]);
  assert.equal(rows[0].limits, limits);
  assert.equal(rows[2].limits, null);
});

test('tokens per model over the last 7 days', () => {
  const today = new Date().toISOString().slice(0, 10);
  const totals = recentTokens({ days: [{ date: '2000-01-01', models: { a: { usage_tokens: 5 } } },
    { date: today, models: { a: { usage_tokens: 7 }, b: { usage_tokens: 2 } } }] });
  assert.deepEqual(totals, { a: 7, b: 2 });
});
