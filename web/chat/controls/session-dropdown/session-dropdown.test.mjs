// The session list's row block helpers. The old dropdown controller and list were replaced by the
// session shelf (shelf.browser.test.mjs); this module remains.
import test from 'node:test';
import assert from 'node:assert/strict';

globalThis.location = { search: '', origin: 'http://localhost' };
const { rowFlag, isLive, elapsed, duration, flagToggle, notePending } = await import('./row.js');

test('a settled row shows typing dots only while its note is still pending', () => {
  assert.equal(notePending({ run_status: 'completed', notification_pending: true }), true);
  assert.equal(notePending({ run_status: 'completed', notification_pending: true, notification: 'Done' }), false);
  assert.equal(notePending({ run_status: 'completed', notification_pending: false }), false);
  assert.equal(notePending({ run_status: 'running', notification_pending: true }), false);
  assert.equal(rowFlag({ run_status: 'completed', notification_pending: true }), '', 'flag stays blank until set');
});

test('a row shows the queued or approval flag, else the undismissed settled flag, and none while live', () => {
  assert.equal(rowFlag({ run_status: 'queued', flag: 'done' }), 'queued');
  assert.equal(rowFlag({ run_status: 'waiting_approval' }), 'awaiting_approval');
  assert.equal(rowFlag({ run_status: 'running', flag: 'done' }), '');
  assert.equal(rowFlag({ run_status: 'completed', flag: 'done' }), 'done');
  assert.equal(rowFlag({ run_status: 'completed', flag: 'done', flag_dismissed: true }), '');
  assert.equal(rowFlag(null), '');
  assert.equal(isLive({ run_status: 'recovery' }), true);
  assert.equal(isLive({ run_status: 'completed' }), false);
});

test('ages and run durations read as short units', () => {
  const now = Date.now() / 1000;
  assert.equal(elapsed(0), '');
  assert.equal(elapsed(now - 45), '45s');
  assert.equal(elapsed(now - 12 * 60), '12m');
  assert.equal(elapsed(now - 3 * 3600), '3h');
  assert.equal(elapsed(now - 2 * 86400), '2d');
  assert.equal(elapsed(now - 3 * 604800), '3w');
  assert.equal(duration(now - 12), '12s');
  assert.equal(duration(now - 72), '1m 12s');
  assert.equal(duration(now - 3600 - 240), '1h 4m');
  assert.equal(duration(0), '');
});

test('Mark Dismissed and Mark Active toggle only a settled flagged row', () => {
  assert.deepEqual(flagToggle({ flag: 'done', flag_run_id: 'r1' }), { title: 'Mark Dismissed', glyph: 'bell-off', changes: { flag_dismissed: true, flag_run_id: 'r1' } });
  assert.deepEqual(flagToggle({ flag: 'done', flag_run_id: 'r1', flag_dismissed: true }), { title: 'Mark Active', glyph: 'bell-ring', changes: { flag_dismissed: false, flag_run_id: 'r1' } });
  assert.equal(flagToggle({ flag: 'done' }), null, 'no run id');
  assert.equal(flagToggle({ flag: 'done', flag_run_id: 'r1', run_status: 'running' }), null, 'live rows cannot be dismissed');
  assert.equal(flagToggle({ run_status: 'completed' }), null);
});
