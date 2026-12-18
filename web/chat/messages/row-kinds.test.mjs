import test from 'node:test';
import assert from 'node:assert/strict';
import { kindOf } from './row-kinds.js';

// A passed build audit gets its own card; every other notice stays a run notice.
test('an audit notice is its own kind and other notices stay run notices', () => {
  assert.equal(kindOf({ role: 'notice', content: { kind: 'audit', text: 'Passed' } }), 'audit_notice');
  assert.equal(kindOf({ role: 'notice', content: { status: 'failed' } }), 'run_notice');
});
