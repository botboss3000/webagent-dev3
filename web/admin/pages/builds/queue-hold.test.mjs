import assert from 'node:assert/strict';
import test from 'node:test';
import { holdView } from './queue-hold.js';

const hold = (over = {}) => ({job_id: '6c749763-2fb7-4448-ae93-8c7644b56af9', task_id: 'remove-tier-model-lists',
  session: 'Tier lists', operation: 'build_deploy', finished_at: 1797172001, waiting: 3,
  reason: 'host job authorization expired', serving: true, hot: false, ...over});

test('without a held release there is nothing to settle', () => {
  assert.equal(holdView(null), null);
  assert.equal(holdView({}), null);
});

test('a serving release offers adopt and says why it stopped and who waits', () => {
  const view = holdView(hold());
  assert.equal(view.action, 'adopt');
  assert.equal(view.label, 'Adopt');
  assert.equal(view.title, 'It is the release running now');
  assert.equal(view.text, 'It was cut off while going live: host job authorization expired. 3 builds wait until this is settled.');
});

test('a hot UI release that is not serving offers mark not installed', () => {
  const view = holdView(hold({serving: false, hot: true, operation: 'ui_deploy', waiting: 1}));
  assert.equal(view.action, 'mark_not_installed');
  assert.equal(view.title, 'It is not the release running now');
  assert.match(view.text, /1 build waits/);
});

test('a backend release that is not serving offers nothing and says who can recover it', () => {
  const view = holdView(hold({serving: false}));
  assert.equal(view.action, null);
  assert.match(view.text, /access to the server/);
});
