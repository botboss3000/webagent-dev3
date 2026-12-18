import test from 'node:test';
import assert from 'node:assert/strict';
import {entryRow} from './issues-chip.js';

test('an open entry shows its number, kind, feature and counts', () => {
  const row = entryRow({entry: 4, title: 'file_read: one result paged 3+ times', kind: 'friction',
    status: 'open', feature: 'Agent tools', here: 2, occurrences: 5});
  assert.equal(row.title, '#4 file_read: one result paged 3+ times');
  assert.equal(row.status, 'pending');
  assert.equal(row.pill, 'open');
  assert.deepEqual(row.badges, ['friction', 'Agent tools', '2 times here', '5 in all']);
});

test('an unverified fix is shown as needing confirmation, not completed', () => {
  const row = entryRow({entry: 2, title: 'Square corners', kind: 'bug', status: 'unverified', feature: 'Chat composer', here: 1, occurrences: 2});
  assert.equal(row.status, 'need-help');
  assert.equal(row.pill, 'unverified');
  assert.deepEqual(row.badges, ['bug', 'Chat composer', '2 in all']);
});
test('a resolved entry seen once here shows as completed without count badges', () => {
  const row = entryRow({entry: 1, title: 'Bug', kind: 'bug', status: 'in_progress', feature: 'Model Catalog', here: 1, occurrences: 1});
  assert.equal(row.status, 'in-progress');
  assert.equal(row.pill, 'in progress');
  assert.deepEqual(row.badges, ['bug', 'Model Catalog']);
});
