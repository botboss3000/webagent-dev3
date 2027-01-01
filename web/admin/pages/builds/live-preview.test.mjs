// What the Live preview lane and panel say (live-preview.js).
import test from 'node:test';
import assert from 'node:assert/strict';
import {copyLine, laneChips, showing, taskTag} from './live-preview.js';

const view = more => ({on: true, tasks: [], groups: [], built_at: 100, now: 104, behind_since: null, error: null, ...more});

test('the panel says how old the copy is, and why it is behind', () => {
  assert.equal(copyLine(view()).text, 'Updated 4 s ago · No open task changes pages');
  assert.equal(copyLine(view({tasks: [{shown: true}, {shown: false}]})).text, 'Updated 4 s ago · 1 of 2 tasks included');
  assert.match(copyLine(view({behind_since: 104 - 240})).text, /^Behind since 4 min ago/);
  assert.match(copyLine(view({error: 'No room.'})).text, /could not be made again: No room\. You see the last good copy\. Updated 4 s ago · /);
  assert.match(copyLine(view({error: 'No room.', built_at: null})).text, /could not be made: No room\. You see the last good copy, or the release if there is none yet\. No open/);
  assert.match(copyLine(view({behind_since: 1})).text, /Updated 4 s ago/);
  assert.equal(copyLine(view({on: false})).text, 'Off. You see the release, as everyone else does.');
  assert.equal(copyLine(view({on: false}), true).text, 'Off.', "a task's own view is not the release");
});

test('the state chip takes the colour of the copy, and a settled clash has no chip', () => {
  assert.equal(laneChips(view())[0].tone, 'success');
  assert.equal(laneChips(view({behind_since: 1}))[0].tone, 'warning');
  assert.deepEqual(laneChips(view({on: false})).map(chip => chip.text), ['Off']);
  const groups = [{id: 'g', kind: 'conflict', members: [{task_id: 'a', shown: true}, {task_id: 'b', shown: false}, {task_id: 'c', shown: false}]}];
  assert.equal(laneChips(view({groups}))[1].text, 'Conflict: b +1');
});

test('a task says what keeps it out or where its release stands', () => {
  assert.deepEqual(taskTag({state: 'editing', left_out: 'back_end'}), ['needs back-end not live: left out', 'warning']);
  assert.deepEqual(taskTag({state: 'queued', queue_place: 2}), ['queued #2', '']);
  assert.equal(taskTag({state: 'sent_back'})[1], 'danger');
});

test('showing a task lets it in first when it is left out, then picks it in its group', () => {
  const group = {id: 'v'}, pick = {action: 'pick', group: 'v', task: 'k'};
  assert.deepEqual(showing({key: 'k', left_out: 'version'}, group), [pick]);
  for (const left_out of ['left_out', 'back_end']) assert.deepEqual(showing({key: 'k', left_out}, group), [{action: 'leave_out', task: 'k', out: false}, pick]);
  assert.deepEqual(showing({key: 'k', left_out: 'left_out'}, undefined), [{action: 'leave_out', task: 'k', out: false}]);
  assert.deepEqual(taskTag({state: 'editing', left_out: 'left_out'}), ['left out by you', '']);
});
