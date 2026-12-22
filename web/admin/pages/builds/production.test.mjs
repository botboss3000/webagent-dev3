import test from 'node:test';
import assert from 'node:assert/strict';
import {PLAN, asJob, isOpen, releaseStrip} from './production.js';
import {cardModel} from './card-detail.js';
import {stagesOf} from './card-stages.js';
import {laneOf} from './lanes.js';

const NOW = 100000;
const ran = (start, ...times) => { const names = ['export', 'credential_guard', 'build', 'installers', 'push', 'dev_tag', 'upload'], stages = {}; let at = start;
  times.forEach((seconds, i) => { stages[names[i]] = seconds == null ? {started_at: at} : {started_at: at, finished_at: at + seconds}; at += seconds || 0; }); return {stages, end: at}; };
const past = [ran(1000, 10, 20, 1000, 2000, 30, 5, 100), ran(9000, 10, 30, 1200, 2400, 40, 5, 140)].map(({stages, end}, i) => ({id: 'p' + i, status: 'published', stages, finished_at: end}));
const read = release => { const {job, read} = asJob(release, past, NOW), model = cardModel({main: job, snapshot: read, jobs: [], now: NOW, reason: job.reason}); return {job, model, ...stagesOf(model.rows, {job, now: NOW, plan: PLAN})}; };

test('a running release has four stages, its place and a remaining range', () => {
  const release = {id: 'r', status: 'running', requested_at: NOW - 2000, decided_at: NOW - 1330, stages: ran(NOW - 1330, 10, 20, 1100, null).stages}, {job, model, stages, at} = read(release);
  assert.equal(laneOf(job).id, 'production');
  assert.deepEqual(stages.map(stage => [stage.name, stage.state, stage.steps.length]), [['Prepare', 'done', 2], ['Build', 'done', 1], ['Installers', 'current', 1], ['Publish', 'upcoming', 3]]);
  assert.equal(at, 2);
  assert.deepEqual(stages[2].usual, [2000, 2400]);
  assert.deepEqual(model.totals.remaining, [1800 + 135, 2200 + 185]);
  assert.deepEqual(model.totals.normal, [3165, 3825]);
  assert.equal(releaseStrip(release, {job, model}, NOW).word, 'On track');
});
test('waiting, denied, failed and published each say so', () => {
  const strip = release => { const {job, model} = read(release); return releaseStrip(release, {job, model}, NOW); };
  assert.deepEqual([strip({id: 'a', status: 'awaiting_approval', requested_at: NOW - 60, stages: {}})].map(({tone, word, seconds}) => [tone, word, seconds]), [['warning', 'Needs approval', 60]]);
  assert.deepEqual([strip({id: 'b', status: 'denied', requested_at: NOW - 90, finished_at: NOW - 30, stages: {}})].map(({tone, word, seconds}) => [tone, word, seconds]), [['danger', 'Denied after', 60]]);
  const failed = {id: 'c', status: 'failed', requested_at: 0, finished_at: NOW - 100, error: 'cargo test failed', stages: ran(NOW - 700, 10, 20, null).stages};
  assert.equal(strip(failed).tone, 'danger');
  const shown = read(failed);
  assert.deepEqual(shown.stages.map(stage => stage.state), ['done', 'failed', 'upcoming', 'upcoming']);
  assert.equal(shown.stages[1].seconds, 570);
  assert.equal(shown.model.failure.error, 'cargo test failed');
  assert.equal(strip(past[1]).word, 'Released in');
});
test('a published release leaves out stages it never ran, and only open ones hold the lane', () => {
  const {stages} = ran(500, 10, 20, 900), release = {id: 'q', status: 'published', requested_at: 0, finished_at: 1500, stages: {...stages, push: {started_at: 1430, finished_at: 1460}}};
  assert.deepEqual(read(release).stages.map(stage => stage.name), ['Prepare', 'Build', 'Publish']);
  assert.deepEqual(['awaiting_approval', 'approved', 'running', 'published', 'failed', 'denied', 'interrupted'].filter(status => isOpen({status})), ['awaiting_approval', 'approved', 'running']);
});
