import assert from 'node:assert/strict';
import test from 'node:test';
import { holdView } from './queue-hold.js';

const hold = (over = {}) => ({job_id: '6c749763-2fb7-4448-ae93-8c7644b56af9', task_id: 'remove-tier-model-lists',
  session: 'Tier lists', operation: 'build_deploy', finished_at: 1797172001, waiting: 3,
  reason: 'host job authorization expired', serving: true, hot: false, ...over});

test('no hold shows no banner', () => {
  assert.equal(holdView(null), null);
  assert.equal(holdView({}), null);
});

test('a serving release offers adopt and names the job, task and session', () => {
  const view = holdView(hold());
  assert.equal(view.action, 'adopt');
  assert.equal(view.label, 'Adopt');
  assert.match(view.headline, /3 jobs are waiting/);
  assert.match(view.detail, /6c749763 \(build_deploy, task remove-tier-model-lists, session “Tier lists”\)/);
  assert.match(view.check, /is the one running now/);
});

test('a hot UI release that is not serving offers mark not installed', () => {
  const view = holdView(hold({serving: false, hot: true, operation: 'ui_deploy', waiting: 1}));
  assert.equal(view.action, 'mark_not_installed');
  assert.match(view.headline, /1 job is waiting/);
});

test('a backend release that is not serving offers nothing and names the operator', () => {
  const view = holdView(hold({serving: false}));
  assert.equal(view.action, null);
  assert.match(view.advice, /local operator/);
});
