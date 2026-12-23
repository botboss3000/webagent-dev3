import assert from 'node:assert/strict';
import test from 'node:test';
import {cardModel, stepRows, verdict, verdictLine} from './card-detail.js';

const NOW = 1797794400;
const running = (over = {}) => ({job_id: 'job-1', task_id: 'task-a', operation: 'build_deploy', status: 'running',
  created_at: NOW - 1200, started_at: NOW - 1100, ...over});
const stages = {
  finished_stages: [{id: '1', stage: 'dependencies', seconds: 197, normal: [90, 240], samples: 20},
    {id: '2', stage: 'compile tests', seconds: 157, normal: [120, 300], samples: 20, where: 'sidekick'}],
  running_stages: [{id: '3', stage: 'release build', seconds: 400, normal: [250, 420], samples: 20}],
  upcoming_stages: [{id: '4', stage: 'package release', normal: [60, 120], samples: 20}],
  background: [{name: 'rollback save', status: 'completed', seconds: 21, result: null}],
  remaining_seconds: [60, 200], job_normal: [900, 1500], idle_seconds: 12
};

test('verdict compares seconds with the p50-p90 range', () => {
  assert.equal(verdict([100, 200], 50), 'on track');
  assert.equal(verdict([100, 200], 150), 'above median');
  assert.equal(verdict([100, 200], 250), 'slow');
  assert.equal(verdict(null, 10), 'no baseline');
});

test('coarse stages and early work become rows; early work is marked', () => {
  const rows = stepRows(stages, false);
  assert.deepEqual(rows.map(row => [row.name, row.state]), [['dependencies', 'done'], ['compile tests', 'done'],
    ['release build', 'running'], ['package release', 'upcoming'], ['rollback save', 'done']]);
  assert.equal(rows[1].where, 'sidekick');
  assert.equal(rows[4].early, true);
});

test('a running job with recent output is working and lists its slowest steps', () => {
  const model = cardModel({main: running(), snapshot: stages, now: NOW});
  assert.equal(model.mode, 'working');
  assert.equal(model.headline, 'release build');
  assert.deepEqual(model.totals.slowest.map(row => row.name), ['release build', 'dependencies', 'compile tests']);
  assert.equal(model.totals.queue, 100);
});

test('a running job silent past 15 minutes reads as possibly stuck', () => {
  const model = cardModel({main: running(), snapshot: {...stages, idle_seconds: 1000}, now: NOW});
  assert.equal(model.mode, 'stuck');
  assert.match(model.headline, /no output for 16\.6 min/);
});

test('a resource wait is waiting, not work, and its row is a waiting row', () => {
  const snapshot = {...stages, verdict: 'waiting for engine-check',
    running_stages: [{id: '1', stage: 'dependencies', seconds: 4, waited_seconds: 700, normal: [90, 240]}]};
  const model = cardModel({main: running(), snapshot, now: NOW});
  assert.equal(model.mode, 'waiting');
  assert.match(model.waits[0].text, /Waiting for engine-check/);
  assert.equal(model.waits[0].seconds, 700);
  assert.equal(model.rows.find(row => row.name === 'dependencies' && row.state === 'waiting').waited, 700);
});

test('a queued job names what it waits behind, with the session from the job list', () => {
  const snapshot = {queue: {position: 2, total_pending: 3, blocker: {kind: 'running_job', job_id: 'abcd1234', detail: 'running release build for another task'},
    jobs_ahead: [{job_id: 'abcd1234', running_seconds: 600}]},
  queued_behind: [{job_id: 'abcd1234-0000', task_id: 'root-split', name: 'Root split', status: 'running', phase: 'building_api'}]};
  const model = cardModel({main: running({status: 'queued', started_at: undefined}), snapshot, now: NOW,
    jobs: [{task_id: 'root-split', session_name: 'Root chat'}]});
  assert.equal(model.mode, 'waiting');
  assert.match(model.waits[0].text, /Waiting behind job abcd1234/);
  assert.equal(model.waits[0].since, NOW - 1200);
  assert.match(model.waits[1].text, /Behind root-split \(session “Root chat”\) · running · building for 10\.0 min/);
  assert.match(model.waits[2].text, /Position 2 of 3/);
});

test('a broker install drain names its task and session', () => {
  const snapshot = {queue: {position: 1, blocker: {kind: 'drain', detail: "broker maintenance drain for task x's broker install (session S)"}}};
  const model = cardModel({main: running({status: 'queued'}), snapshot, now: NOW});
  assert.match(model.waits[0].text, /Held for a broker install: broker maintenance drain for task x/);
});

test('a failed job names the failing step, first error line and failing tests', () => {
  const model = cardModel({main: running({status: 'failed', finished_at: NOW}), snapshot: {...stages, failed_tests: ['a::b']},
    now: NOW, reason: '\nrelease compile failed: error[E0425]\nmore'});
  assert.equal(model.mode, 'failed');
  assert.equal(model.failure.step, 'release build');
  assert.equal(model.failure.error, 'release compile failed: error[E0425]');
  assert.deepEqual(model.failure.tests, ['a::b']);
});

test('the broker detail block, when present, supplies steps, waits, check and merge facts', () => {
  const snapshot = {...stages, detail: {
    steps: [{id: '3a', name: 'tests', state: 'running', seconds: 120, normal: [170, 240], where: 'sidekick', idle_seconds: 3,
      tests: {done: 412, total: 1166, failed: 0, current: 'storage::replay'}},
    {id: '3b', name: 'optimized compile', state: 'running', seconds: 130, last_line: 'Compiling webagent-chat'}],
    waiting: null,
    check: {kind: 'test', profile: 'default', threads: 8, where: 'sidekick', counts_as_evidence: true},
    merge: {group: 'grp-1234567890', members: [{job_id: 'm1aaaaaaaa', task_id: 'a', route: 'finish --if-checked'}]},
    totals: {queue_seconds: 30, slowest: [{name: 'optimized compile', seconds: 130}]}}};
  const model = cardModel({main: running({operation: 'check'}), snapshot, now: NOW});
  assert.deepEqual(model.rows.map(row => row.id), ['3a', '3b']);
  assert.equal(model.rows[0].tests.total, 1166);
  assert.deepEqual(model.check, ['full Rust test suite', 'default profile', '8 threads', 'on sidekick', 'counts as release/merge evidence']);
  assert.equal(model.merge.members[0].route, 'finish --if-checked');
  assert.equal(model.totals.queue, 30);
});

test('a check re-queued by a broker restart says so while queued', () => {
  const model = cardModel({main: running({status: 'queued', operation: 'check'}), snapshot: {queue: {position: 1, blocker: {kind: 'queue_order', detail: 'waiting for an earlier job'}}},
    now: NOW, reason: 'broker restarted; check queued again'});
  assert.ok(model.waits.some(wait => wait.text === 'Re-queued after a broker restart'));
});

test('a resource wait wins over a long silence: waiting, never possibly stuck', () => {
  const snapshot = {...stages, idle_seconds: 2000, verdict: 'waiting for engine-check',
    running_stages: [{id: '1', stage: 'dependencies', seconds: 4, waited_seconds: 1900}]};
  assert.equal(cardModel({main: running(), snapshot, now: NOW}).mode, 'waiting');
});

test('a finished resource wait from the broker detail is named with its holder', () => {
  const snapshot = {...stages, detail: {totals: {queue_seconds: 10, slowest: [],
    resource_wait: {resource: 'engine-check', seconds: 737, phase: 'test', behind_job: '92ff693a-26de', behind_task: 'queue-hold-alert'}}}};
  const model = cardModel({main: running({status: 'cancelled', finished_at: NOW}), snapshot, now: NOW,
    jobs: [{task_id: 'queue-hold-alert', session_name: 'Queue hold'}]});
  assert.equal(model.pastWait, 'Waited 12.2 min for engine-check behind job 92ff693a (queue-hold-alert, session “Queue hold”) before tests');
});

test('stand-in rows before step data loads keep an unknown sample count', () => {
  const rows = stepRows({running_stages: [{id: '1', stage: 'building', seconds: null, normal: null, samples: null}]}, false);
  assert.equal(rows[0].samples, null);
  assert.equal(rows[0].state, 'running');
});

test('no progress read yet means no last-output claim', () => {
  assert.equal(cardModel({main: running(), snapshot: {}, now: NOW}).idle, null);
});

const withSteps = steps => ({...stages, detail: {steps, waiting: null, totals: {slowest: []}}});

test('verdict 1: a queued job waiting for a broker install names it, the time and who is ahead', () => {
  const snapshot = {queue: {position: 2, blocker: {kind: 'drain', task_id: 'check-deps-fetch', session: 'Broker speed B1'}},
    queued_behind: [{job_id: 'j1', task_id: 'root-split-r2c1', name: 'Root split R2c1', status: 'running'}]};
  const model = cardModel({main: running({status: 'queued', created_at: NOW - 1500}), snapshot, now: NOW,
    jobs: [{task_id: 'root-split-r2c1', session_name: 'Root split 1'}]});
  const line = verdictLine(model, {now: NOW, readAt: NOW});
  assert.equal(line.tone, 'waiting');
  assert.equal(line.text, 'Waiting, not working: a broker install by task check-deps-fetch (session “Broker speed B1”) for 25.0 min, behind root-split-r2c1 (session “Root split 1”)');
});

test('verdict 1: a resource lease from the broker detail names the holder', () => {
  const snapshot = {...stages, detail: {steps: [], waiting: {kind: 'resource', label: 'Waiting for engine-check (component busy)', seconds: 700,
    behind: {job_id: '92ff693a', task_id: 'queue-hold-alert', session: 'Queue hold'}}}};
  const line = verdictLine(cardModel({main: running(), snapshot, now: NOW}), {now: NOW, readAt: NOW, age: 20});
  assert.equal(line.text, 'Waiting, not working: engine-check (component busy) for 12.0 min, behind queue-hold-alert (session “Queue hold”)');
});

test('verdict 1: the publication slot is a wait, not work', () => {
  const main = running({phase: 'waiting_publication', phase_history: [{phase: 'waiting_publication', at: NOW - 90}]});
  const line = verdictLine(cardModel({main, snapshot: stages, now: NOW}), {now: NOW, readAt: NOW});
  assert.equal(line.text, 'Waiting, not working: the publication slot (another release is publishing) for 90 s');
});

test('verdict 2: working names the step, where, time and last output', () => {
  const model = cardModel({main: running(), now: NOW, snapshot: withSteps([
    {id: '3a', name: 'tests', state: 'running', seconds: 120, normal: [170, 240], where: 'sidekick', idle_seconds: 40},
    {id: '3b', name: 'optimized compile', state: 'running', seconds: 200, normal: [250, 420], where: 'server', idle_seconds: 3,
      last_line: 'Compiling webagent-chat v0.1.0'}])});
  assert.equal(verdictLine(model, {now: NOW, readAt: NOW}).text,
    'Working: optimized compile on server for 3.3 min (+1 beside it); last output 3 s ago: Compiling webagent-chat v0.1.0');
});

test('verdict 3: silent past the step p90 is amber, past 15 min is red', () => {
  const step = idle => withSteps([{id: '1', name: 'optimized compile', state: 'running', seconds: 900, normal: [250, 420], idle_seconds: idle}]);
  const quiet = verdictLine(cardModel({main: running(), snapshot: step(500), now: NOW}), {now: NOW, readAt: NOW});
  assert.equal(quiet.tone, 'quiet');
  assert.equal(quiet.text, 'No output for 8.3 min (normal for this step is up to 7.0 min) · optimized compile');
  const stuck = verdictLine(cardModel({main: running(), snapshot: step(1000), now: NOW}), {now: NOW, readAt: NOW});
  assert.equal(stuck.tone, 'stuck');
  assert.match(stuck.text, /^Possibly stuck: no output for 16\.6 min/);
});

test('verdict 4: a stale read keeps the line and says how old it is; no read at all says the broker is silent', () => {
  const model = cardModel({main: running(), now: NOW, snapshot: withSteps([{id: '1', name: 'tests', state: 'running', seconds: 60, idle_seconds: 2}])});
  // The line is frozen as it stood when read: 60 s on the step, output 2 s before, greyed (tone old).
  const old = verdictLine(model, {now: NOW, readAt: NOW - 120, age: 120});
  assert.equal(old.tone, 'old');
  assert.match(old.text, /^Working: tests on server for 60 s; last output 2 s ago · as of .*; broker silent 2.0 min$/);
  // Silence never turns into "possibly stuck": 20 min without an answer still shows the frozen line.
  assert.match(verdictLine(model, {now: NOW, readAt: NOW - 1200, age: 1200}).text, /^Working: tests .*broker silent 20.0 min$/);
  const none = verdictLine(cardModel({main: running(), snapshot: {}, now: NOW}), {now: NOW, readAt: null, askedAt: NOW - 95});
  assert.deepEqual(none, {tone: 'silent', text: 'Broker did not answer for 95 s; showing the state from the job list'});
});

test('finished cards have no verdict line', () => {
  assert.equal(verdictLine(cardModel({main: running({status: 'completed', finished_at: NOW}), snapshot: stages, now: NOW})), null);
});
