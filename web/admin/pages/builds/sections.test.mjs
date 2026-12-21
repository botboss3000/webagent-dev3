import test from 'node:test';
import assert from 'node:assert/strict';
import {splitSections, checkName, comingState, receiptStages, combinedParts, RECENT_RELEASES} from './sections.js';

const NOW = 1_800_000_000;
const group = (task, jobs) => {
  const sorted = [...jobs].sort((a, b) => b.created_at - a.created_at);
  const main = sorted[0];
  return {key: task, task_id: task, jobs: sorted, main, others: sorted.slice(1),
    active: !['completed', 'failed', 'cancelled', 'stale', 'uncertain', 'interrupted'].includes(main.status)};
};
const job = (id, status, extra = {}) => ({job_id: id, status, operation: 'build_deploy', created_at: NOW - 1000, ...extra});

test('only running and queued jobs hold a place in line; a decision or a finished card has none', () => {
  const groups = [group('a', [job('a1', 'running')]), group('b', [job('b1', 'queued')]),
    group('c', [job('c1', 'needs_decision')]), group('d', [job('d1', 'completed', {finished_at: NOW - 10})])];
  const parts = splitSections(groups, [], NOW);
  assert.deepEqual(parts.now.map(item => item.key), ['a', 'b', 'c']);
  assert.deepEqual(parts.place.get('a'), {index: 0, total: 2});
  assert.deepEqual(parts.place.get('b'), {index: 1, total: 2});
  assert.equal(parts.place.get('c'), undefined);
  assert.equal(parts.place.get('d'), undefined);
});

test('recent keeps the last three finished releases, a failure first; checks alone do not count', () => {
  const groups = [
    group('ok1', [job('r1', 'completed', {finished_at: NOW - 100})]),
    group('ok2', [job('r2', 'completed', {finished_at: NOW - 200})]),
    group('bad', [job('r3', 'failed', {finished_at: NOW - 300, reason: 'compile failed\nmore'})]),
    group('old', [job('r4', 'completed', {finished_at: NOW - 400})]),
    group('checks', [job('k1', 'completed', {operation: 'check', check_task: 'test', finished_at: NOW - 50})])];
  const parts = splitSections(groups, [], NOW);
  assert.equal(parts.recent.length, RECENT_RELEASES);
  assert.deepEqual(parts.recent.map(item => item.release.job_id), ['r3', 'r1', 'r2']);
  assert.deepEqual(parts.older.map(item => item.release.job_id), ['r4']);
});

test('a failed release with a live retry shows once, on its task card in Now, not among recent releases', () => {
  const groups = [group('fix', [job('retry', 'running', {created_at: NOW - 100}), job('failed', 'failed', {created_at: NOW - 900, finished_at: NOW - 800})]),
    group('ok', [job('r1', 'completed', {finished_at: NOW - 50})])];
  const parts = splitSections(groups, [], NOW);
  assert.deepEqual(parts.now.map(item => item.key), ['fix']);
  assert.deepEqual(parts.now[0].jobs.map(item => item.job_id), ['retry', 'failed']);
  assert.deepEqual([...parts.recent, ...parts.older].map(item => item.release.job_id), ['r1']);
});

test('coming lists open tasks with nothing running, newest activity first, and dims a task idle over a day', () => {
  const groups = [group('busy', [job('b1', 'running')]), group('ready', [job('k1', 'completed', {operation: 'check', check_task: 'check', created_at: NOW - 600})])];
  const tasks = [
    {label: 'busy', state: 'owned', heartbeat: NOW - 5, scopes: []},
    {label: 'ready', state: 'owned', heartbeat: NOW - 60, idle_seconds: 300, created: NOW - 7200, session: 'Chat A',
      scopes: ['module:backend:chat', 'path:a.rs', 'path:b.rs']},
    {label: 'idle', state: 'owned', heartbeat: NOW - 30, idle_seconds: 30, created: NOW - 4 * 86400, scopes: ['module:ui']}];
  const parts = splitSections(groups, tasks, NOW);
  assert.deepEqual(parts.coming.map(row => row.label), ['ready', 'idle']);
  const ready = parts.coming[0];
  assert.deepEqual(ready.modules, ['backend:chat']);
  assert.equal(ready.paths, 2);
  assert.equal(ready.state.text, 'Checks passed, ready to release');
  assert.equal(ready.dim, false);
  // Last activity is the newest job's time, not the keep-alive heartbeat; a check's summary is not the task's name.
  assert.equal(ready.lastJob, NOW - 600);
  assert.equal(ready.summary, '');
  // With the broker's last_activity_at the row says when the task really last changed.
  const edited = splitSections(groups, [{label: 'ready', state: 'owned', heartbeat: NOW - 5, last_activity_at: NOW - 120}], NOW).coming[0];
  assert.equal(edited.lastActivity, NOW - 120);
  assert.equal(edited.lastActive, NOW - 120);
  assert.equal(parts.coming[1].dim, true);
  assert.equal(parts.coming[1].state.text, 'Editing');
});

test('coming states in plain words', () => {
  assert.equal(comingState({state: 'orphaned'}).text, 'Owner stopped sending keep-alives');
  assert.equal(comingState({state: 'owned'}, job('x', 'failed', {reason: 'UI tests failed twice: a.mjs\nrest'})).text,
    'Parked after a failed release: UI tests failed twice: a.mjs');
  assert.equal(comingState({state: 'owned'}, job('x', 'failed', {operation: 'check', check_task: 'test', reason: 'boom'})).text,
    'Last check failed: boom');
});

test('checks are named by kind, with a non-default feature profile', () => {
  assert.equal(checkName({check_task: 'check', feature_profile: 'default'}), 'Compile check');
  assert.equal(checkName({check_task: 'check', feature_profile: 'live'}), 'Compile check (live features)');
  assert.equal(checkName({check_task: 'test'}), 'Full test check');
  assert.equal(checkName({check_task: 'test', test_filter: 'storage::'}), 'Focused test check');
  assert.equal(checkName({check_task: 'ui_test'}), 'Page test check');
  assert.equal(checkName({check_task: 'python_test'}), 'Broker Python check');
  // A job row without the kind uses the progress read's check facts, else the plain word.
  assert.equal(checkName({operation: 'check'}, {kind: 'clippy', profile: 'core'}), 'Lint check (core features)');
  assert.equal(checkName({operation: 'check'}), 'Check');
});

test('an older release draws its steps from its receipt; a step left open by an earlier attempt is not shown', () => {
  const steps = receiptStages({status: 'failed', phase_timings: [
    {phase: 'building_api', outcome: 'completed', seconds: 812, where: 'server'},
    {phase: 'frontend_tests', outcome: 'running', seconds: null},
    {phase: 'frontend_tests', outcome: 'failed', seconds: 95, where: 'sidekick', reused_from: null}]}).detail.steps;
  assert.deepEqual(steps.map(step => [step.state, step.seconds, step.where]), [['done', 812, 'server'], ['failed', 95, 'sidekick']]);
  assert.equal(receiptStages({phase_timings: [{phase: 'x', seconds: null}]}), null);
});

test('a combined check lists its parts in request order, the test build after the dependencies', () => {
  const job = {check_task: 'combined', check_parts: ['dependencies', 'test:storage', 'test:attachment', 'compile:live', 'compile:default'],
    combined_test_build: {status: 'passed', seconds: 450.2, covers_default: true},
    check_parts_result: [{part: 'dependencies', status: 'passed', seconds: 12.4}, {part: 'test:storage', status: 'failed', seconds: 122,
      failing_tests: ['a::one', 'a::two', 'a::three', 'a::four']}, {part: 'test:attachment', status: 'not_run', seconds: 0, reason: 'the test build failed'},
      {part: 'compile:live', status: 'passed', seconds: 107, where: 'sidekick'}, {part: 'compile:default', status: 'reused', seconds: 0}]};
  assert.deepEqual(combinedParts(job).map(part => part.text), ['dependencies 12 s ✓', 'test build 450 s ✓',
    'test:storage 122 s ✗: a::one, a::two, a::three', 'test:attachment not run: the test build failed', 'compile:live 107 s ✓ (sidekick)', 'compile:default reused']);
  assert.equal(checkName(job), 'Combined check');
  // Before the results arrive the requested parts show as pending; a row without parts shows nothing extra.
  assert.deepEqual(combinedParts({check_task: 'combined', check_parts: ['dependencies']}).map(part => part.text), ['dependencies …']);
  // A part the test build covered shows no seconds of its own (the test build's time is not counted twice).
  assert.deepEqual(combinedParts({check_task: 'combined', combined_test_build: {status: 'passed', seconds: 389.1},
    check_parts_result: [{part: 'dependencies', status: 'passed', seconds: 33.1},
      {part: 'compile:default', status: 'passed', seconds: 389.1, covered_by: 'test build', tests_compiled: true},
      {part: 'compile:live', status: 'passed', seconds: 393.6, where: 'sidekick'}]}).map(part => part.text),
    ['dependencies 33 s ✓', 'test build 389 s ✓', 'compile:default ✓ (by the test build)', 'compile:live 394 s ✓ (sidekick)']);
  assert.deepEqual(combinedParts({check_task: 'check'}), []);
});
