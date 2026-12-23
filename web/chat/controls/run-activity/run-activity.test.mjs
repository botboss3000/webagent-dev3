import test from 'node:test';
import assert from 'node:assert/strict';
import {activityState, promptsFor, newestRun} from './run-activity.js';

const live = (run) => run.status === 'running';

test('a live run or a sending note makes the control show progress', () => {
  assert.equal(activityState([{status: 'running', created_at: 1}], live), 'running');
  assert.equal(activityState([], live, true), 'running');
});

test('the newest finished run decides between suggestions and the fixed prompts', () => {
  // The older run was saved last (its late status), so it comes first in the list.
  const runs = [{status: 'failed', created_at: 1}, {status: 'completed', created_at: 2, suggestions: ['Add tests', 'Ship it']}];
  assert.equal(newestRun(runs).status, 'completed');
  assert.equal(activityState(runs, live), 'completed');
  assert.deepEqual(promptsFor('completed', runs), ['Add tests', 'Ship it']);
  assert.equal(activityState([{status: 'stopped', created_at: 3}], live), 'failed');
  assert.deepEqual(promptsFor('failed', runs), ['Retry', 'Continue']);
});

test('no run shows nothing and suggestions are capped at three', () => {
  assert.equal(activityState([], live), '');
  const runs = [{status: 'completed', created_at: 1, suggestions: ['a', 'b', 'c', 'd', '', 7]}];
  assert.deepEqual(promptsFor('completed', runs), ['a', 'b', 'c']);
  assert.deepEqual(promptsFor('running', runs), []);
});
