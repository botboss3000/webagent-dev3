// The session list's row block helpers and its layered configuration. The old dropdown controller
// and list were replaced by the session shelf (shelf.browser.test.mjs); these two modules remain.
import test from 'node:test';
import assert from 'node:assert/strict';

globalThis.location = { search: '', origin: 'http://localhost' };
const { loadSessionDropdownConfig, sessionDropdownConfig, setSessionDropdownOverlay } = await import('./config.js');
const { rowFlag, isLive, elapsed, duration, flagToggle } = await import('./row.js');

function serve(handler) {
  globalThis.fetch = async (url) => handler(String(url));
}
const json = (body, ok = true) => ({ ok, json: async () => body });

test('configuration deep-merges the surface overlay over the common settings', async () => {
  serve(() => json({ common: { menu: { rename: true, delete: true }, footer: { enabled: true } }, mobile: { menu: { delete: false }, footer: { enabled: false } } }));
  assert.equal(await loadSessionDropdownConfig(), true);
  assert.deepEqual(sessionDropdownConfig('chat_mobile'), { menu: { rename: true, delete: false }, footer: { enabled: false } });
  assert.deepEqual(sessionDropdownConfig('chat_desktop'), { menu: { rename: true, delete: true }, footer: { enabled: true } });
  assert.deepEqual(sessionDropdownConfig('unknown'), { menu: { rename: true, delete: true }, footer: { enabled: true } });
  assert.equal(await loadSessionDropdownConfig(), false, 'an identical reload reports no change');
});

test('a failed or invalid reload keeps the last good settings', async () => {
  const good = sessionDropdownConfig('chat_mobile');
  const warn = console.warn;
  console.warn = () => {};
  try {
    serve(() => json({}, false));
    assert.equal(await loadSessionDropdownConfig(), false);
    serve(() => json({ nope: true }));
    assert.equal(await loadSessionDropdownConfig(), false);
    serve(() => { throw new Error('offline'); });
    assert.equal(await loadSessionDropdownConfig(), false);
  } finally {
    console.warn = warn;
  }
  assert.deepEqual(sessionDropdownConfig('chat_mobile'), good);
});

test('the agent overlay layers over the file and cannot poison prototypes', () => {
  setSessionDropdownOverlay(JSON.parse('{"common":{"menu":{"delete":false}},"__proto__":{"polluted":true},"mobile":{"footer":{"enabled":true}}}'));
  assert.equal(sessionDropdownConfig('chat_desktop').menu.delete, false);
  assert.equal(sessionDropdownConfig('chat_mobile').footer.enabled, true);
  assert.equal(({}).polluted, undefined);
  setSessionDropdownOverlay(['not', 'an', 'object']);
  assert.equal(sessionDropdownConfig('chat_desktop').menu.delete, true, 'a non-object overlay is dropped');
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
