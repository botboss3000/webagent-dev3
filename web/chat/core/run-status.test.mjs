// The shared live-run list: the widget and the corner chat hold auto-posts while a run recovers.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const { isLiveRunStatus, LIVE_RUN_STATUSES } = await import('./run-status.js');

test('unfinished run states are live; ended ones are not', () => {
  for (const status of ['running', 'queued', 'waiting_approval', 'waiting_gate', 'waiting_external', 'recovery', 'ready', 'resuming']) {
    assert.equal(isLiveRunStatus(status), true, status);
  }
  for (const status of ['completed', 'failed', 'cancelled', 'stopped', '', undefined]) {
    assert.equal(isLiveRunStatus(status), false, String(status));
  }
  assert.equal(LIVE_RUN_STATUSES.size, 8);
});

test('the website widget and the corner chat use the shared list', () => {
  for (const file of ['../../embed/embed-app.js', '../../shell/site-chat.js']) {
    const source = readFileSync(new URL(file, import.meta.url), 'utf8');
    assert.match(source, /from '\.\.\/chat\/core\/run-status\.js'/, file);
    assert.doesNotMatch(source, /const ACTIVE = \[/, file);
  }
});
