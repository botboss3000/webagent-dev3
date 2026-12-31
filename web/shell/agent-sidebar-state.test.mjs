import test from 'node:test';
import assert from 'node:assert/strict';
import { arrange, visibleIds, moveBy, moveTo, toggleStar, menuItems } from './agent-sidebar-state.js';

const actions = (agent) => menuItems(agent).map((item) => item.action);

test('the agent menu offers owners management, others leaving, and the default agent only opening', () => {
  assert.deepEqual(actions({ id: 'a', owned: true }), ['open', 'rename', 'archive', 'delete']);
  assert.deepEqual(actions({ id: 'a', owned: false }), ['open', 'leave-archive', 'leave']);
  assert.deepEqual(actions({ id: 'a', owned: false, personal: true }), ['restore']);
  assert.deepEqual(actions({ id: 'a', owned: true, archived: true }), ['unarchive', 'delete']);
  assert.deepEqual(actions({ id: 'a', owned: false, archived: true }), []);
  assert.deepEqual(actions({ id: 'shared_default', owned: true }), ['open']);
});

const agents = (...ids) => ids.map((id) => ({ id }));

test('first load stars every agent in the server order', () => {
  assert.deepEqual(arrange(agents('a', 'b')), { order: ['a', 'b'], starred: ['a', 'b'], hide_unstarred: false });
});

test('saved order wins, gone agents drop, new agents join the bottom starred', () => {
  const view = arrange(agents('a', 'b', 'c'), { order: ['b', 'gone', 'a'], starred: ['b'], hide_unstarred: true });
  assert.deepEqual(view, { order: ['b', 'a', 'c'], starred: ['b', 'c'], hide_unstarred: true });
});

test('the filter hides unstarred agents without reordering', () => {
  assert.deepEqual(visibleIds({ order: ['a', 'b', 'c'], starred: ['c', 'a'], hide_unstarred: true }), ['a', 'c']);
  assert.deepEqual(visibleIds({ order: ['a', 'b'], starred: [], hide_unstarred: false }), ['a', 'b']);
});

test('moving by keyboard steps over hidden agents and stops at the ends', () => {
  assert.deepEqual(moveBy(['a', 'b', 'c'], ['a', 'c'], 'c', -1), ['c', 'a', 'b']);
  assert.deepEqual(moveBy(['a', 'b'], ['a', 'b'], 'a', -1), ['a', 'b']);
  assert.deepEqual(moveBy(['a', 'b'], ['a', 'b'], 'a', 1), ['b', 'a']);
});

test('a drop places the agent before or after its target', () => {
  assert.deepEqual(moveTo(['a', 'b', 'c'], 'a', 'c', true), ['b', 'c', 'a']);
  assert.deepEqual(moveTo(['a', 'b', 'c'], 'c', 'a', false), ['c', 'a', 'b']);
  assert.deepEqual(moveTo(['a', 'b'], 'a', 'a', true), ['a', 'b']);
});

test('starring toggles and keeps sidebar order', () => {
  assert.deepEqual(toggleStar({ order: ['a', 'b', 'c'], starred: ['c'] }, 'a'), ['a', 'c']);
  assert.deepEqual(toggleStar({ order: ['a', 'b'], starred: ['a', 'b'] }, 'a'), ['b']);
});

test('the build agents can only be opened: no rename, archive or delete', () => {
  for (const id of ['build_auditor', 'broker_steward']) {
    assert.deepEqual(menuItems({ id, owned: true }).map((item) => item.action), ['open'], id);
  }
});
