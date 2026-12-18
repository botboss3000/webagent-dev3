import test from 'node:test';
import assert from 'node:assert/strict';
import {planRows, draftPlan} from './tasks-chip.js';

test('saved plans are picked out of the artifacts, newest plan number first', () => {
  const rows = planRows([
    {id: 'plan-1', kind: 'plan', title: 'First', created_at: 30},
    {id: 'notes', kind: 'ui_element', title: 'Widget'},
    {id: 'plan-10', kind: 'plan', title: 'Tenth', created_at: 10},
    {id: 'plan-2', kind: 'plan', title: 'Second', created_at: 20},
    {id: '', kind: 'plan'},
  ]);
  assert.deepEqual(rows.map(row => row.id), ['plan-10', 'plan-2', 'plan-1']);
  assert.deepEqual(planRows(null), []);
});

test('a set_execution_mode call waiting for approval becomes a Draft plan row', () => {
  const draft = draftPlan([
    {id: 'old', status: 'completed', pending: null},
    {id: 'r', status: 'waiting_approval', pending: {name: 'set_execution_mode', arguments: {mode: 'auto', plan: {
      title: 'Ship it', goal: 'Do the thing', criteria: 'Tests pass',
      checklist: [{label: 'Edit'}, {label: 'Check'}]}}}},
  ]);
  assert.equal(draft.id, 'draft');
  assert.equal(draft.kind, 'plan');
  assert.equal(draft.title, 'Ship it');
  assert.deepEqual(draft.sections, [
    {label: 'Goal', value: 'Do the thing'},
    {label: 'Done when', value: 'Tests pass'},
    {label: 'Checklist', value: '1. [ ] Edit\n2. [ ] Check'},
  ]);
});

test('no draft without a pending plan', () => {
  assert.equal(draftPlan([{id: 'r', status: 'waiting_approval', pending: {name: 'shell_exec', arguments: {plan: {title: 'x'}}}}]), null);
  assert.equal(draftPlan([{id: 'r', status: 'waiting_approval', pending: {name: 'set_execution_mode', arguments: {mode: 'ask'}}}]), null);
  assert.equal(draftPlan([{id: 'r', status: 'completed', pending: {name: 'set_execution_mode', arguments: {plan: {title: 'x'}}}}]), null);
  assert.equal(draftPlan(undefined), null);
});
