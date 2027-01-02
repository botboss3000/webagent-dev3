import assert from 'node:assert/strict';
import test from 'node:test';
import { humanDuration, ruleLabel, stewardModel, sessionHref } from './steward.js';

const incident = (over = {}) => ({id: 'i1', rule: 'wait_other', title: 'Waiting on task x', task: 'task-a',
  task_session: 'Build chat', task_session_id: 's1', waited_seconds: 300, waiting_on_user: false,
  steward_action: null, steward_session_id: null, cause: null, fix_task: null, fix_commit: null, ...over});

test('no steward key means no lane', () => {
  assert.equal(stewardModel({jobs: []}), null);
  assert.equal(stewardModel(null), null);
});

test('durations read as short human text', () => {
  assert.equal(humanDuration(45), '45s');
  assert.equal(humanDuration(720), '12m');
  assert.equal(humanDuration(3900), '1h 5m');
  assert.equal(humanDuration(3600), '1h');
  assert.equal(humanDuration(183600), '2d 3h');
  assert.equal(humanDuration(null), '—');
});

test('open incidents list waiting-on-user first, then the longest wait', () => {
  const model = stewardModel({steward: {summary: {open: 3, longest_wait_seconds: 3900, runs_active: 1, waiting_on_user: 1},
    open: [incident({id: 'a', waited_seconds: 3900}), incident({id: 'b', waited_seconds: 60, waiting_on_user: true}),
      incident({id: 'c', waited_seconds: 600})], recent_closed: [], repeats: {}}});
  assert.deepEqual(model.open.map(i => i.id), ['b', 'a', 'c']);
  assert.equal(model.summary.longest_wait, '1h 5m');
  assert.equal(model.open[0].action, '');
  assert.equal(model.open[0].rule, 'Waiting on another task');
});

test('steward chat links and short fix commits', () => {
  const model = stewardModel({steward: {open: [incident({steward_action: 'nudged', steward_session_id: 'st-9'})],
    recent_closed: [incident({id: 'z', cause: 'claim held', fix_task: 'fix-it', fix_commit: '0123456789abcdef'})]}});
  assert.equal(model.open[0].chat, sessionHref('st-9'));
  assert.equal(model.open[0].chat, '/app?session=st-9');
  assert.equal(model.closed[0].fix_commit, '01234567');
  assert.equal(model.closed[0].cause, 'claim held');
});

test('repeats count per rule, most recurring first, zeros dropped', () => {
  const model = stewardModel({steward: {repeats: {queued_idle: 1, stage_stalled: 4, timer_missed: 0, odd_rule: 2}}});
  assert.deepEqual(model.repeats.map(r => [r.label, r.count]), [['Stage stalled', 4], ['odd_rule', 2], ['Queued but idle', 1]]);
  assert.equal(ruleLabel('provider_error'), 'Provider error');
  assert.equal(ruleLabel('uncertain_hold'), 'Release to settle');
  assert.equal(ruleLabel('late_audit_fault'), 'Fault found after release');
  // #406: the two problems the Steward card now shows.
  assert.equal(ruleLabel('helper_outdated'), 'Host helper out of date');
  assert.equal(ruleLabel('app_offline'), 'App cut off from the internet');
  assert.equal(ruleLabel('container_down'), 'Tool worker or browser down');
  assert.equal(ruleLabel('install_uncommitted'), 'Broker install not released');
  // 12-27: the broker's own faults, and a release only the user can let go on.
  assert.deepEqual(['audit_question', 'test_by_chance', 'release_fault', 'closeout_stuck'].map(ruleLabel),
    ['Audit needs your answer', 'Broker test fails by chance', 'Broker fault in a release', 'Release not closed']);
});
