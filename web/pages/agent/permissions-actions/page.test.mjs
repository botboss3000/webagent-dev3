import assert from 'node:assert/strict';
import test from 'node:test';
import { repeatText } from './repeat-text.js';

test('the tool-use line names only the repeat counts that happened', () => {
  assert.equal(repeatText({ held: 2, low: 0, asked: 1, approved: 1, declined: 0, expired: 1 }),
    'repeats: 2 held, 1 approved, 1 expired');
  assert.equal(repeatText({ held: 0, low: 3, asked: 0, approved: 0, declined: 0, expired: 0 }),
    'repeats: 3 low-risk');
  assert.equal(repeatText({ held: 0, low: 0, asked: 0, approved: 0, declined: 0, expired: 0 }), '');
  // An older server sends no repeats.
  assert.equal(repeatText(undefined), '');
});
