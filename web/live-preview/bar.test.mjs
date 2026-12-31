// What the live preview's bar says (bar.js): nothing without a conflict, versions or a late copy.
import test from 'node:test';
import assert from 'node:assert/strict';
import { message, offRequest } from './bar.js';

const member = (task_id, shown, version) => ({ key: 'k-' + task_id, task_id, shown, version });
const clash = (...members) => ({ id: 'g', kind: 'conflict', members });
const versions = { id: 'v', kind: 'versions', name: 'chat header', members: [member('a', true, 'A'), member('b', false, 'B')] };

test('no bar without something to choose or to warn about', () => {
  assert.equal(message(null), null);
  assert.equal(message({ on: false }), null);
  assert.equal(message({ on: true, groups: [], outdated_minutes: null }), null);
});

test('a conflict names the task that is not shown, and how many more', () => {
  assert.deepEqual(message({ on: true, groups: [clash(member('one', true), member('two', false))] }),
    { text: 'Conflict with two', link: true });
  const more = [clash(member('one', true), member('two', false), member('three', false)), clash(member('x', true), member('two', false))];
  assert.equal(message({ on: true, groups: more }).text, 'Conflict with two +1 more');
});

test('versions are switched in place; a conflict comes first', () => {
  assert.deepEqual(message({ on: true, groups: [versions] }), { versions: [versions] });
  assert.equal(message({ on: true, groups: [versions, clash(member('one', true), member('two', false))] }).text, 'Conflict with two');
});

test('a late copy and a page that did not start come before everything', () => {
  assert.deepEqual(message({ on: true, outdated_minutes: 4, groups: [versions] }), { text: 'Preview out of date (4 min)', link: true });
  assert.equal(message({ on: true, groups: [versions] }, false).broken, true);
});

test('turning off closes a task view of this browser, else switches the account off', () => {
  assert.deepEqual(offRequest({ on: true, own: true }), { action: 'close' });
  assert.deepEqual(offRequest({ on: true, own: false }), { action: 'switch', on: false });
  assert.deepEqual(offRequest(null), { action: 'switch', on: false });
});
