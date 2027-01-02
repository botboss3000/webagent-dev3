import test from 'node:test';
import assert from 'node:assert/strict';
import {above, inherited, levelEntries} from './level-rules.js';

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
test('an unset choice never names a model the level may not use', () => {
  const roster = {roles: {standard: {entry_id: 'big'}}, mode_models: {plan: 'other', quick: 'big'}};
  assert.equal(inherited(record, order, 'visitor', roster, ['small']), 'small', 'neither the level above nor the agent: the first it has');
  assert.equal(inherited(record, order, 'member', roster, ['big', 'small']), 'big');
  assert.equal(inherited(record, order, 'visitor', roster, ['small'], 'quick'), undefined);
  assert.equal(inherited(record, order, 'visitor', roster, ['small', 'other'], 'plan'), 'other');
  assert.equal(inherited(record, order, 'member', roster, ['big', 'other'], 'plan'), undefined, 'a named default outranks the agent\'s mode model');
});
