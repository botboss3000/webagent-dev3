import test from 'node:test';
import assert from 'node:assert/strict';
import {AUDIT_MODES, readAuditor, writeAuditor} from './auditor-setting.js';

test('a saved setting reads as one agent and one choice', () => {
  assert.deepEqual(readAuditor(null), {agent: '', mode: 'off'});
  assert.deepEqual(readAuditor({}), {agent: '', mode: 'off'});
  assert.deepEqual(readAuditor({report: 'a'}), {agent: 'a', mode: 'report'});
  assert.deepEqual(readAuditor({prebuild: 'a'}), {agent: 'a', mode: 'blocking'});
  assert.deepEqual(readAuditor({prebuild: 'a', report: 'a'}), {agent: 'a', mode: 'blocking'});
  // Off keeps the agent.
  assert.deepEqual(readAuditor({prebuild: '', report: '', auditor: 'a'}), {agent: 'a', mode: 'off'});
  assert.deepEqual(readAuditor({report: 'a', auditor: 'a'}), {agent: 'a', mode: 'report'});
  // The agent that really runs is shown, not a hand-edited remembered one.
  assert.deepEqual(readAuditor({report: 'b', auditor: 'a'}), {agent: 'b', mode: 'report'});
  assert.deepEqual(readAuditor({prebuild: 'b', auditor: 'a'}), {agent: 'b', mode: 'blocking'});
});

test('each choice writes the whole setting and keeps the agent', () => {
  const old = {_instructions: 'keep', prebuild: '', postbuild: 'old-post', second: 'old-second', docs: 'd', steward: 's', report: 'x'};
  // The retired post-build roles of an old file are not written back.
  const base = {_instructions: 'keep', docs: 'd', steward: 's', auditor: 'a'};
  const write = mode => writeAuditor(old, {auditor: 'a', mode, docs: 'd', steward: 's'});
  assert.deepEqual(write('off'), {...base, prebuild: '', report: ''});
  assert.deepEqual(write('report'), {...base, prebuild: '', report: 'a'});
  assert.deepEqual(write('blocking'), {...base, prebuild: 'a', report: ''});
  // Without an agent nothing runs, whatever was chosen.
  assert.deepEqual(writeAuditor(old, {auditor: '', mode: 'blocking', docs: 'd', steward: 's'}),
    {...base, prebuild: '', report: '', auditor: ''});
  // No _instructions in, none out.
  const bare = writeAuditor({}, {auditor: 'a', mode: 'report'});
  assert.deepEqual(bare, {prebuild: '', docs: '', steward: '', report: 'a', auditor: 'a'});
  assert.ok(!('_instructions' in bare));
});

test('the three choices are in order', () => {
  assert.deepEqual(AUDIT_MODES.map(([value]) => value), ['off', 'report', 'blocking']);
});
