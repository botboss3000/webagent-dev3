import test from 'node:test';
import assert from 'node:assert/strict';

const { LIVE_RUN_STATUSES, isLiveRunStatus } = await import('./run-status.js');

test('live run statuses are the eight states that keep a run going', () => {
  assert.deepEqual([...LIVE_RUN_STATUSES].sort(), ['queued', 'ready', 'recovery', 'resuming', 'running', 'waiting_approval', 'waiting_external', 'waiting_gate']);
});

test('recovery, ready and resuming count as live; settled states do not', () => {
  for (const status of ['recovery', 'ready', 'resuming', 'running']) assert.equal(isLiveRunStatus(status), true, status);
  for (const status of ['completed', 'failed', 'stopped', undefined, null, '']) assert.equal(isLiveRunStatus(status), false, String(status));
});
