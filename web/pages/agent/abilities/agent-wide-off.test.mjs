// #737 follow-up: the Abilities page reads and clears agent-wide Offs as live access does.
import test from 'node:test';
import assert from 'node:assert/strict';
import {agentWideOff, toolOnForAgent} from './agent-wide.js';

test('an Off through the wildcard counts, and turning it on keeps the wildcard', () => {
  assert.equal(agentWideOff({file_write: 'off'}, 'file_write'), true);
  assert.equal(agentWideOff({'*': 'off', load_skill: 'auto'}, 'file_write'), true);
  assert.equal(agentWideOff({'*': 'off', load_skill: 'auto'}, 'load_skill'), false);
  assert.equal(agentWideOff({}, 'file_write'), false);
  assert.deepEqual(toolOnForAgent({file_write: 'off', shell: 'off'}, 'file_write'), {shell: 'off'});
  assert.deepEqual(toolOnForAgent({'*': 'off'}, 'file_write'), {'*': 'off', file_write: 'auto'});
});
