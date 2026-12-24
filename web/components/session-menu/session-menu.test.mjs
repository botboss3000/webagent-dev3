import test from 'node:test';
import assert from 'node:assert/strict';

// The module requests its stylesheets when it loads; the rule under test needs no page.
globalThis.document = { querySelector: () => ({ sheet: {} }), addEventListener() {}, head: { append() {} } };
const { rowActions } = await import('./session-menu.js');

const order = ['archive', 'pin', 'refresh'];

test('a row keeps the design\'s order and loses only what it cannot do', () => {
  assert.deepEqual(rowActions({ id: 's' }, order), order);
  assert.deepEqual(rowActions({ id: 's', main_chat: true }, order), ['pin', 'refresh']);
  assert.deepEqual(rowActions({ id: 's', can_delete: false }, order), ['pin', 'refresh']);
  assert.deepEqual(rowActions({ id: 's', shared: true }, order), ['refresh']);
  assert.deepEqual(rowActions({ id: 's' }, []), []);
});
