// web/push/looking.js in plain Node: the chat counts as looked at only while the page is
// visible and focused, the chat is on screen and there was an input within three minutes.
import test from 'node:test';
import assert from 'node:assert/strict';

const store = new Map();
globalThis.localStorage = { getItem: (k) => (store.has(k) ? store.get(k) : null), setItem: (k, v) => store.set(k, v) };
globalThis.window = { addEventListener() {}, innerWidth: 800, innerHeight: 600 };
const page = { visibilityState: 'visible', focused: true };
globalThis.document = { get visibilityState() { return page.visibilityState; }, hasFocus: () => page.focused };
const { looking, touchedAt } = await import('./looking.js');
const surface = (box) => ({ isConnected: true, getBoundingClientRect: () => box });
const shown = surface({ width: 400, height: 300, top: 0, left: 0, bottom: 300, right: 400 });
const me = { user_id: 'u1' };

test('looking needs a visible, focused page, the chat on screen and a recent input', () => {
  touchedAt(1_000_000);
  assert.equal(looking(shown, me, 1_000_000 + 60_000), '1');
  assert.equal(looking(shown, me, 1_000_000 + 181_000), '', 'no input for three minutes');
  page.visibilityState = 'hidden';
  assert.equal(looking(shown, me, 1_000_000), '');
  page.visibilityState = 'visible';
  page.focused = false;
  assert.equal(looking(shown, me, 1_000_000), '');
  page.focused = true;
  assert.equal(looking(surface({ width: 0, height: 0, top: 0, left: 0, bottom: 0, right: 0 }), me, 1_000_000), '');
  assert.equal(looking({ isConnected: false }, me, 1_000_000), '');
});

test('a browser with notifications on names its device', () => {
  touchedAt(2_000_000);
  store.set('webagent.push.u1', JSON.stringify({ device: 'd-here', key: 'k', key_id: 'k1' }));
  assert.equal(looking(shown, me, 2_000_000), 'd-here');
  store.set('webagent.push.u1', JSON.stringify({ device: 'd-here', stopped: true }));
  assert.equal(looking(shown, me, 2_000_000), '1');
});
