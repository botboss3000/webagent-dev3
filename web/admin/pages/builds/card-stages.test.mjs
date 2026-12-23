import assert from 'node:assert/strict';
import test from 'node:test';
import {cardModel} from './card-detail.js';
import {short, usual, stageIndex, stagesOf, place, stripOf, waitLine, expectedStart, worrySeconds} from './card-stages.js';

const NOW = 100000, clock = at => 'T' + Math.round(at - NOW);
const job = (over = {}) => ({job_id: 'build-1', task_id: 'task-a', operation: 'build_deploy', status: 'running', created_at: NOW - 900, started_at: NOW - 700, ...over});
const step = (id, name, state, seconds, normal, over = {}) => ({id, name, state, seconds, normal, ...over});
const steps = [step('1', 'offline dependency check', 'done', 10, [9, 16], {started_at: NOW - 700}), step('2a', 'test build', 'done', 200, [220, 300], {started_at: NOW - 680}),
  step('2b', 'optimized compile', 'done', 400, [280, 400], {started_at: NOW - 600}), step('2c', 'rollback save', 'done', 40, [40, 60], {started_at: NOW - 600}),
  step('3', 'tests', 'running', 120, [150, 210], {started_at: NOW - 120, idle_seconds: 3}), step('', 'API image build', 'upcoming', null, [40, 70]),
  step('', 'UI tests', 'upcoming', null, [100, 140]), step('', 'deploy: recreate api', 'upcoming', null, [12, 20])];
const snapshot = (over = {}) => ({job_normal: [1000, 1400], remaining_seconds: [300, 500], idle_seconds: 3, detail: {steps, waiting: null, totals: {}}, ...over});
const model = (main, snap) => cardModel({main, snapshot: snap, now: NOW});

test('times and ranges read plainly', () => {
  assert.deepEqual([8, 128, 120, 684, 7800].map(short), ['8 s', '2 min 8 s', '2 min', '11 min', '2 h 10 min']);
  assert.deepEqual([[10, 20], [50, 80], [480, 720], [170, 190], [20, 130]].map(usual), ['under 1 min', 'about 1 min', '8 to 12 min', 'about 3 min', 'up to 2 min']);
});

test('step names find their stage', () => {
  const at = names => names.map(stageIndex);
  assert.deepEqual(at(['dependency fetch', 'test build', 'optimized compile', 'tests', 'API packaging', 'loop image build', 'deploy: checking api', 'checking the UI']), [0, 1, 1, 2, 3, 3, 4, 4]);
  assert.deepEqual(at(['dependencies', 'compile tests', 'run tests', 'release build', 'package release', 'UI build and tests', 'deploy and health checks']), [0, 1, 2, 1, 3, 2, 4]);
  assert.deepEqual(at(['rollback save', 'early page tests', 'something new']), [null, null, -1]);
});

test('steps join into stages with their own clock', () => {
  const {stages, at} = stagesOf(model(job(), snapshot()).rows, {job: job(), now: NOW});
  assert.deepEqual(stages.map(stage => [stage.name, stage.state]), [['Setup', 'done'], ['Compile', 'done'], ['Test', 'current'], ['Package', 'upcoming'], ['Go live', 'upcoming']]);
  assert.equal(at, 2);
  // The two compiles overlap: the stage runs from the first start to the last end, and usually takes as long as the longer one.
  assert.deepEqual([stages[1].begins, stages[1].seconds, stages[1].usual], [NOW - 680, 480, [280, 400]]);
  assert.equal(stages[2].seconds, 120);
  // UI tests of the packaged app stay in Package.
  assert.deepEqual(stages[3].usual, [140, 210]);
  assert.deepEqual([stages[3].expected, stages[4].expected], [NOW + 60, NOW + 60 + 175]);
  // 120 of the usual 210 seconds at most; tests, where counted, say it better; a running stage is never full.
  assert.deepEqual(stages.map(stage => Math.round(stage.progress)), [100, 100, 57, 0, 0]);
  const progress = over => stagesOf([step('3', 'tests', 'running', 120, [150, 210], over)], {job: job(), now: NOW}).stages[0].progress;
  // The work beside a stage shows in it, without counting for its time.
  assert.deepEqual(stages[1].parts.map(part => [part.name, part.seconds, part.begins]), [['Test build', 200, NOW - 680], ['Optimized compile', 400, NOW - 600], ['Rollback save', 40, NOW - 600]]);
  assert.deepEqual(stages[4].parts.map(part => [part.name, part.progress]), [['Recreate api', 0]]);
  assert.deepEqual([progress({tests: {done: 30, total: 120}}), progress({seconds: 900})], [25, 96]);
});

test('without start times a stage still has its length, and a failed build stays on the failed stage', () => {
  const plain = steps.map(({started_at, ...rest}) => rest);
  const read = stagesOf(model(job(), snapshot({detail: {steps: plain, waiting: null, totals: {}}})).rows, {job: job(), now: NOW + 5, age: 5});
  assert.deepEqual([read.stages[1].begins, read.stages[1].seconds, read.stages[2].seconds], [null, 400, 125]);
  const failed = job({status: 'failed', finished_at: NOW});
  const after = stagesOf(model(failed, snapshot()).rows, {job: failed, now: NOW});
  assert.deepEqual([after.at, after.stages[2].state, after.stages[3].state], [2, 'failed', 'upcoming']);
});

test('a UI release has a Build stage', () => {
  const ui = job({operation: 'ui_deploy'});
  const rows = [{name: 'UI build', state: 'running', seconds: 5, normal: [18, 30]}, {name: 'UI tests', state: 'upcoming', normal: [90, 140]}, {name: 'switching the UI', state: 'upcoming', normal: [3, 6]}];
  assert.deepEqual(stagesOf(rows, {job: ui, now: NOW}).stages.map(stage => stage.name), ['Build', 'Test', 'Go live']);
});

test('the usual finish keeps its place on the strip, and a late build runs past it', () => {
  const range = [1000, 1400];
  assert.deepEqual([0, 500, 1000, 1200, 1400].map(value => place(value, range)), [0, 28.5, 57, 72.5, 88]);
  assert.ok(place(1800, range) > 90 && place(9000, range) === 100);
  assert.equal(place(10, null), null);
});

test('the strip says how a build is doing', () => {
  const of = (main, snap, start) => { const s = stripOf({job: main, model: model(main, snap), now: NOW, start, clock}); return [s.tone, s.word, s.seconds, s.box]; };
  assert.deepEqual(of(job(), snapshot()), ['running', 'On track', 700, 'usual 17 to 23']);
  assert.deepEqual(of(job({started_at: NOW - 1500}), snapshot()), ['running', 'Taking longer', 1500, 'usual 17 to 23']);
  assert.deepEqual(of(job(), snapshot({idle_seconds: 1000})).slice(0, 2), ['danger', 'Probably stuck']);
  assert.deepEqual(of(job({operation: 'check'}), snapshot()).slice(0, 2), ['running', 'Checking']);
  assert.deepEqual(of(job({status: 'failed', finished_at: NOW - 100}), snapshot()).slice(0, 3), ['danger', 'Failed after', 600]);
  assert.deepEqual(of(job({status: 'completed', finished_at: NOW}), {}), ['success', 'Done in', 700, '']);
  // Green is only for what is finished and live: not for a passed check, nor for a kind or status this page does not know.
  assert.deepEqual(of(job({operation: 'check', status: 'completed', finished_at: NOW}), {}).slice(0, 2), ['ready', 'Passed in']);
  assert.deepEqual(of(job({operation: 'moon_deploy', status: 'completed', finished_at: NOW}), {}).slice(0, 2), ['idle', 'Done in']);
  assert.deepEqual(of(job({status: 'half_done'}), {}).slice(0, 2), ['idle', 'Status “half done” for']);
  const queued = job({status: 'queued', started_at: null});
  assert.deepEqual(of(queued, {}, {in: [300, 500], at: NOW + 400}), ['warning', 'Waiting', 900, 'starts T400']);
  assert.deepEqual(of(queued, {}, null)[3], '');
});

test('a waiting build counts only the builds it has to let through', () => {
  const full = job(), plugin = job({job_id: 'plug-1', operation: 'plugin_deploy'}), check = job({job_id: 'check-1', operation: 'check'});
  const ui = job({job_id: 'ui-1', operation: 'ui_deploy', status: 'queued'}), next = job({job_id: 'full-2', status: 'queued'}), last = job({job_id: 'full-3', status: 'queued'});
  const known = {'build-1': {remaining_seconds: [300, 500]}, 'plug-1': {remaining_seconds: [30, 60]}, 'ui-1': {job_normal: [100, 200]}, 'full-2': {job_normal: [1000, 1400]}, 'full-3': {job_normal: [1000, 1400]}};
  const env = {line: [ui, next, last], running: [full, plugin, check], read: other => known[other.job_id] || {}};
  const rows = waitLine(last, env);
  assert.deepEqual(rows.map(row => row.job.job_id), ['build-1', 'plug-1', 'ui-1', 'full-2', 'full-3']);
  assert.deepEqual(expectedStart(rows, NOW), {in: [1430, 2160], at: NOW + 1795});
  // A UI release does not wait for the full build beside it.
  assert.deepEqual(waitLine(ui, env).map(row => row.job.job_id), ['plug-1', 'ui-1']);
  // One unknown time, or a held queue, leaves the start unknown.
  assert.equal(expectedStart(waitLine(last, {...env, read: other => (other === next ? {} : known[other.job_id])}), NOW), null);
  assert.equal(expectedStart(waitLine(last, {...env, held: true}), NOW), null);
});

test('a step may be quiet for its usual longest time', () => {
  assert.deepEqual([worrySeconds({normal: [150, 210]}), worrySeconds(null), worrySeconds({normal: [5, 9]}), worrySeconds({normal: [900, 4000]})], [240, 300, 120, 900]);
});
