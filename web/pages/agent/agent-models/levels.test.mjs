import test from 'node:test';
import assert from 'node:assert/strict';
import {above, levelEntries} from './level-rules.js';

const order = ['operator', 'level_a', 'member', 'visitor'];
const record = {levels: {level_a: {entry_ids: ['big', 'small'], standard: 'big'}, visitor: {entry_ids: ['small', 'other']}}};

test('a level has its own models without what a level above lacks', () => {
  assert.equal(levelEntries(record, order, 'operator'), null);
  assert.deepEqual(levelEntries(record, order, 'member'), ['big', 'small'], 'nothing of its own: as above');
  assert.deepEqual(levelEntries(record, order, 'visitor'), ['small']);
  assert.equal(levelEntries({}, order, 'visitor'), null);
});
test('an unset choice follows the nearest level above', () => {
  assert.equal(above(record, order, 'visitor', ['standard']), 'big');
  assert.equal(above(record, order, 'level_a', ['standard']), undefined);
});
