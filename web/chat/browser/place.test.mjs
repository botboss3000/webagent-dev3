// Which tab the chat's browser card shows and where it stands (place.js).
import test from 'node:test';
import assert from 'node:assert/strict';
import { cardPlace, cardTab, liveRun, runOfTab, siteOf, tabsOfChat } from './place.js';

const node = (id, runId, cls = '') => ({ id, dataset: { ...(runId ? { publicId: id, runId } : {}) }, classList: { contains: (name) => name === cls } });

test('the card shows the tab of the newest run, not the one the person looked at last', () => {
  const tabs = [{ id: 1, chat: 'c', used: 9, run: { id: 'r1', at: 1 } }, { id: 2, chat: 'c', used: 5, run: { id: 'r2', at: 5 } }, { id: 3, chat: 'd', used: 10, run: { id: 'r3', at: 10 } }];
  assert.equal(cardTab(tabs, 'c').id, 2);
  assert.deepEqual(tabsOfChat(tabs, 'c').map(({ id }) => id), [1, 2]);
  assert.equal(cardTab(tabs, 'x'), null);
  assert.equal(cardTab([{ id: 4, chat: 'c', used: 1 }, { id: 5, chat: 'c', used: 2 }], 'c').id, 5);
});

test('it stays at the end while its run goes on, then behind the last row of that run', () => {
  const dots = node('dots', '', 'chat-typing-ellipsis');
  const nodes = [node('u1', 'r1'), node('a1', 'r1'), node('group'), node('card', '', 'chat-browser-card'), node('u2', 'r2'), node('a2', 'r2')];
  const live = (id) => [{ id, status: 'running' }];
  assert.equal(cardPlace(nodes, 'r1', live('r2')).id, 'u2');
  assert.equal(cardPlace(nodes, 'r2', live('r2')), null);
  assert.equal(cardPlace([...nodes, dots], 'r2', live('r2')), dots);
  assert.equal(cardPlace([...nodes, dots], 'r2', []), dots);
  assert.equal(cardPlace(nodes, 'r0', []), undefined, 'its run is not drawn');
});

test('a run that waits in line is not the one at work', () => {
  assert.equal(liveRun([{ id: 'b', status: 'queued' }, { id: 'a', status: 'waiting_approval' }]), 'a');
  assert.equal(liveRun([{ id: 'b', status: 'queued' }, { id: 'a', status: 'completed' }]), '');
  assert.equal(siteOf('https://www.shop.example/a'), 'shop.example');
  assert.equal(siteOf('x'), '');
});

test('a call the page knew no run for still moves the card, to the run of that moment', () => {
  const runs = [{ id: 'r1', created_at: 10 }, { id: 'r2', created_at: 20 }, { id: 'r3', created_at: 30 }];
  const tabs = [{ id: 1, chat: 'c', used: 12_000, run: { id: 'r1', at: 12_000 } }, { id: 2, chat: 'c', used: 40_000, run: { id: '', at: 21_000 } }];
  assert.equal(cardTab(tabs, 'c').id, 2);
  assert.equal(runOfTab(tabs[1], runs), 'r2', 'not the one at work when the person looked at it later');
  assert.equal(runOfTab(tabs[0], runs), 'r1');
  assert.equal(runOfTab({ used: 31_000 }, runs), 'r3');
  assert.equal(runOfTab({ used: 5000 }, runs), '');
});
