// What the live preview's bar says (bar.js): nothing without a conflict, versions or a late copy.
import test from 'node:test';
import assert from 'node:assert/strict';
import { message, missingControls, offRequest } from './bar.js';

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

test('a draft that no longer fits the release is named, after everything to choose', () => {
  const misfits = [{ task_id: 'mine', files: ['web/a.js', 'web/b.js'] }];
  assert.deepEqual(message({ on: true, groups: [], misfits }),
    { text: 'Shows the release, not the draft of mine: web/a.js +1 more', link: true });
  assert.deepEqual(message({ on: true, groups: [versions], misfits }), { versions: [versions] });
  assert.equal(message({ on: true, groups: [], misfits: [] }), null);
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

test('Builds without its preview controls offers the way out after 20 seconds, no other page does', () => {
  let since = null, missing;
  [missing, since] = missingControls(true, null, since, 1000);
  assert.deepEqual([missing, since], [false, 1000]);
  assert.equal(missingControls(true, null, since, 20999)[0], false);
  assert.equal(missingControls(true, null, since, 21000)[0], true);
  assert.deepEqual(missingControls(true, {}, since, 21000), [false, null]);
  assert.deepEqual(missingControls(false, null, since, 21000), [false, null]);
  assert.equal(message({ on: true }, true, false).broken, true);
  assert.equal(message({ on: false }, true, false), null);
});
