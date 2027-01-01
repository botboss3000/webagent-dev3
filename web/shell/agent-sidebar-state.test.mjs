import test from 'node:test';
import assert from 'node:assert/strict';
import { arrange, visibleIds, moveBy, moveTo, toggleStar, menuItems, isShown, setShown, admit } from './agent-sidebar-state.js';

const actions = (agent) => menuItems(agent).map((item) => item.action);

test('the agent menu offers owners management, others leaving, and the default agent only opening and notifications', () => {
  assert.deepEqual(actions({ id: 'a', owned: true }), ['open', 'notifications', 'rename', 'archive', 'delete']);
  assert.deepEqual(actions({ id: 'a', owned: false }), ['open', 'notifications', 'leave-archive', 'leave']);
  assert.deepEqual(actions({ id: 'a', owned: false, personal: true }), ['restore']);
  assert.deepEqual(actions({ id: 'a', owned: true, archived: true }), ['unarchive', 'delete']);
  assert.deepEqual(actions({ id: 'a', owned: false, archived: true }), []);
  assert.deepEqual(actions({ id: 'shared_default', owned: true }), ['open', 'notifications']);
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
    assert.deepEqual(menuItems({ id, owned: true }).map((item) => item.action), ['open', 'notifications'], id);
  }
});

test('the session shelf shows the starred agents until a tick decides, and a tick changes no star', () => {
  let saved = { order: ['a', 'b', 'c'], starred: ['a', 'b'] };
  const shown = () => saved.order.filter((id) => isShown(saved, id)).join('');
  assert.equal(shown(), 'ab');
  saved = { ...saved, ...setShown(saved, 'c', true) };
  saved = { ...saved, ...setShown(saved, 'a', false) };
  assert.equal(shown(), 'bc');
  assert.deepEqual(saved.starred, ['a', 'b']);
  assert.equal(shown(saved = { ...saved, starred: ['a', 'b', 'c'] }), 'bc');
  assert.equal(shown(saved = { ...saved, starred: [] }), 'c');
  assert.equal(isShown(saved, 'new'), true, 'an agent not saved yet counts as starred');
  assert.equal(isShown({ ...saved, shelf_hidden: ['new'] }, 'new'), false);
  saved = { ...saved, ...setShown({ ...saved, order: ['b', 'c'] }, 'c', false) };
  assert.deepEqual([saved.shelf_shown, saved.shelf_hidden], [[], ['c']], 'an agent that is gone is forgotten');
});

test('a new agent arrives ticked while nothing is unticked, and unticked once the person chose', () => {
  const ticks = (list, saved) => { const view = admit(agents(...list), saved); return view.order.filter((id) => isShown(view, id)).join(''); };
  const all = { order: ['a', 'b'], starred: ['a', 'b'] };
  assert.equal(ticks(['a', 'b', 'n']), 'abn', 'nothing saved yet');
  assert.equal(ticks(['a', 'b', 'n'], all), 'abn');
  assert.equal(ticks(['a', 'b', 'n'], { ...all, shelf_hidden: ['a'] }), 'b');
  assert.equal(ticks(['a', 'b', 'n'], { ...all, starred: ['a'], shelf_hidden: ['b'] }), 'an', 'an unstarred agent was never ticked');
  assert.equal(ticks(['a', 'b', 'n'], { ...all, mine: ['a'], shelf_hidden: ['a'] }), 'bn', 'an archived agent is no choice');
  assert.equal(ticks(['a', 'b', 'n'], { ...all, starred: [] }), '');
  // Met twice, as the page draws again, it stays as it came.
  const once = admit(agents('a', 'b', 'n'), { ...all, shelf_hidden: ['a'] });
  assert.deepEqual(admit(agents('a', 'b', 'n'), once), once);
  assert.deepEqual(once.shelf_hidden, ['a', 'n']);
});
