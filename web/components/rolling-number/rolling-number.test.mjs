import test from 'node:test';
import assert from 'node:assert/strict';
import {passing} from './rolling-number.js';

test('a place passes the digits between, up as the number grows and down as it shrinks', () => {
  assert.deepEqual(passing('3', '4', true), ['3', '4']);
  assert.deepEqual(passing('9', '0', true), ['9', '0'], 'a full place turns over, it does not run back');
  assert.deepEqual(passing('0', '9', false), ['0', '9']);
  assert.deepEqual(passing('1', '5', true), ['1', '2', '3', '4', '5']);
  assert.deepEqual(passing('5', '1', false), ['5', '4', '3', '2', '1']);
  assert.deepEqual(passing('', '1', true), ['', '1'], 'a new place rolls in from empty');
});
