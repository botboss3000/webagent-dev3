import test from 'node:test';
import assert from 'node:assert/strict';
import {leaseLeft, workBadge} from './work.js';

test('the lease reads in minutes, then hours, and says when it ran out', () => {
  assert.equal(leaseLeft(1000 + 12 * 60, 1000), '12 min left');
  assert.equal(leaseLeft(1000 + 5 * 3600, 1000), '5 h left');
  assert.equal(leaseLeft(900, 1000), 'lease ran out');
});

test('only an entry with a live attempt gets the badge', () => {
  assert.equal(workBadge({}), '');
  assert.match(workBadge({work: {attempt: 3, worker: 'w', lease_expires_at: Date.now() / 1000 + 600}}), /^being worked on · 10 min left$/);
});
