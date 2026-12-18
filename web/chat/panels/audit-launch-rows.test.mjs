import test from 'node:test';
import assert from 'node:assert/strict';
import { launchState } from './audit-launch-rows.js';

test('an auditor row shows running, a verdict word or timed out', () => {
  assert.equal(launchState({ status: 'launched', verdict: null }), 'running');
  assert.equal(launchState({ status: 'finished', verdict: 'pass' }), 'passed');
  assert.equal(launchState({ status: 'finished', verdict: 'revise' }), 'changes requested');
  assert.equal(launchState({ status: 'timed_out', verdict: null }), 'timed out');
  assert.equal(launchState({ status: 'expired' }), 'timed out');
});
