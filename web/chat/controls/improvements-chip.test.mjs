import assert from 'node:assert/strict';
import test from 'node:test';
import {reportRow} from './improvements-chip.js';

test('a settled report shows its outcome and evidence as steps', () => {
  const row = reportRow({id: 'r1', tool: 'file_read', kind: 'not_found', count: 2, status: 'settled',
    draft: 'Hint the path', outcome: 'expected', note: 'missing on purpose', section: 's1', evidence: ['no such file']});
  assert.equal(row.title, 'r1 file_read: not_found');
  assert.equal(row.status, 'completed');
  assert.equal(row.pill, 'expected');
  assert.deepEqual(row.badges, ['2 times', 's1']);
  assert.equal(row.subtasks[0].title, 'Why: missing on purpose');
  assert.equal(row.subtasks[1].title, 'no such file');
});

test('a detected report waits for its draft', () => {
  const row = reportRow({id: 'r2', tool: '', kind: 'build_failed', count: 1, status: 'detected'});
  assert.equal(row.status, 'pending');
  assert.equal(row.description, 'No draft yet.');
  assert.deepEqual(row.subtasks, []);
});
