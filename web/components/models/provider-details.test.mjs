import test from 'node:test';
import assert from 'node:assert/strict';
import { modelAccounts, overLimit, providerTipHtml } from './provider-details.js';

const over = { status: 'over', windows: [{ name: 'week', used_percent: 100 }] };
const clients = [
  { id: 'c1', name: 'Sidekick', routes: [{ id: 'claude', provider: 'claude_bridge', limits: { status: 'ok', windows: [] } },
    { id: 'codex', provider: 'codex_bridge', limits: over }] },
  { id: 'c2', name: 'Laptop', routes: [{ id: 'codex', provider: 'codex_bridge', limits: null }] },
];

test('a bridge model runs on each matching route; other providers are one account', () => {
  assert.deepEqual(modelAccounts({ provider: 'codex_bridge', bridge_route: 'codex' }, clients).map((a) => a.place),
    ['Sidekick · route codex', 'Laptop · route codex']);
  assert.deepEqual(modelAccounts({ provider: 'codex_bridge', bridge_clients: ['c1'] }, clients).map((a) => a.key),
    ['route:c1:codex']);
  assert.equal(modelAccounts({ provider: 'grok_bridge' }, clients)[0].place, 'Paired computer not shown here');
  assert.deepEqual(modelAccounts({ provider: 'deepseek' }, clients), [{ key: 'provider:deepseek', bridge: false, limits: null }]);
});

test('over limit only when every account reports it', () => {
  assert.equal(overLimit(modelAccounts({ provider: 'codex_bridge', bridge_clients: ['c1'] }, clients)), true);
  assert.equal(overLimit(modelAccounts({ provider: 'codex_bridge' }, clients)), false);
  assert.equal(overLimit(modelAccounts({ provider: 'deepseek' }, clients)), false);
});

test('tooltip escapes names and lists the other models on the account', () => {
  const html = providerTipHtml('Codex <b>', modelAccounts({ provider: 'codex_bridge', bridge_clients: ['c1'] }, clients),
    () => ['Luna & Terra']);
  assert.match(html, /Codex &lt;b&gt;/);
  assert.match(html, /Sidekick · route codex/);
  assert.match(html, /ac-provider-tip-over">Over limit/);
  assert.match(html, /Also on this account: Luna &amp; Terra/);
  assert.match(providerTipHtml('DeepSeek', modelAccounts({ provider: 'deepseek' })), /Limits not reported/);
});
