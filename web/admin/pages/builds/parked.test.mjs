import assert from 'node:assert/strict';
import test from 'node:test';
import { countdown, parkedView } from './parked.js';

const release = (over = {}) => ({job_id: '6c749763-2fb7-4448-ae93-8c7644b56af9', task_id: 'park-r3',
  summary: 'Waiting releases panel', parked_at: 1000, park_expires_at: 1900, extendable: true,
  reason: 'auditor working', ...over});

test('countdown shows minutes and seconds and never goes below zero', () => {
  assert.equal(countdown(905), '15:05');
  assert.equal(countdown(59.9), '0:59');
  assert.equal(countdown(-3), '0:00');
});

test('a parked release counts down against the broker clock and offers +5 min', () => {
  const view = parkedView(release(), 1000);
  assert.equal(view.left, 'Expires in 15:00');
  assert.equal(view.extendable, true);
  assert.match(view.title, /Waiting releases panel \(job 6c749763\)/);
  assert.equal(view.reason, 'auditor working');
});

test('+5 min is hidden at the parking limit and once the deadline passes', () => {
  assert.equal(parkedView(release({extendable: false}), 1000).extendable, false);
  const expired = parkedView(release(), 2000);
  assert.equal(expired.left, 'Expiring now');
  assert.equal(expired.extendable, false);
});
