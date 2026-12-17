import test from 'node:test';
import assert from 'node:assert/strict';
import { launchState, anyRunning, readAuditLaunches } from './audit-launch-rows.js';

test('an auditor row shows running, a verdict word or timed out', () => {
  assert.equal(launchState({ status: 'launched', verdict: null }), 'running');
  assert.equal(launchState({ status: 'finished', verdict: 'pass' }), 'passed');
  assert.equal(launchState({ status: 'finished', verdict: 'revise' }), 'changes requested');
  assert.equal(launchState({ status: 'timed_out', verdict: null }), 'timed out');
  assert.equal(launchState({ status: 'expired' }), 'timed out');
});

test('rows keep refreshing only while an auditor is launched without a verdict', () => {
  assert.equal(anyRunning([{ status: 'launched', verdict: null }]), true);
  assert.equal(anyRunning([{ status: 'finished', verdict: 'pass' }, { status: 'launched', verdict: 'pass' }]), false);
  assert.equal(anyRunning(null), false);
});

test('a refused or failed read is an empty list and a good read keeps its rows', async () => {
  const rows = [{ role: 'prebuild', session_id: 's1', status: 'finished', verdict: 'pass' }];
  assert.deepEqual(await readAuditLaunches('b-1', async () => ({ ok: true, json: async () => ({ launches: rows }) })), rows);
  assert.deepEqual(await readAuditLaunches('b-1', async () => ({ ok: false })), []);
  assert.deepEqual(await readAuditLaunches('b-1', async () => { throw new Error('offline'); }), []);
});
