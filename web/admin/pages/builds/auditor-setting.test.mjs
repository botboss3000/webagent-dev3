import test from 'node:test';
import assert from 'node:assert/strict';
import {AUDIT_MODES, BUILD_AUDITOR, readAuditSetting, readAuditor, writeAuditor} from './auditor-setting.js';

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
  // The retired roles of an old file are not written back.
  const base = {_instructions: 'keep', steward: 's', auditor: 'a'};
  const write = mode => writeAuditor(old, {auditor: 'a', mode, steward: 's'});
  assert.deepEqual(write('off'), {...base, prebuild: '', report: ''});
  assert.deepEqual(write('report'), {...base, prebuild: '', report: 'a'});
  assert.deepEqual(write('blocking'), {...base, prebuild: 'a', report: ''});
  // Without an agent nothing runs, whatever was chosen.
  assert.deepEqual(writeAuditor(old, {auditor: '', mode: 'blocking', steward: 's'}),
    {...base, prebuild: '', report: '', auditor: ''});
  // No _instructions in, none out.
  const bare = writeAuditor({}, {auditor: 'a', mode: 'report'});
  assert.deepEqual(bare, {prebuild: '', steward: '', report: 'a', auditor: 'a'});
  assert.ok(!('_instructions' in bare));
});

test('the three choices are in order', () => {
  assert.deepEqual(AUDIT_MODES.map(([value]) => value), ['off', 'report', 'blocking']);
});

test('the page keeps the saved agent ids and names the built-in auditor when none is saved', () => {
  assert.equal(BUILD_AUDITOR, 'build_auditor');
  assert.deepEqual(readAuditSetting(null), {auditor: 'build_auditor', mode: 'off', steward: ''});
  assert.deepEqual(readAuditSetting({auditor: 'x', steward: 's', report: 'x'}), {auditor: 'x', mode: 'report', steward: 's'});
  assert.deepEqual(readAuditSetting({prebuild: 'b', auditor: 'a', steward: 's'}), {auditor: 'b', mode: 'blocking', steward: 's'});
});

test('saving a mode from the page writes the saved agent ids back unchanged', () => {
  const saved = {_instructions: 'keep', prebuild: 'agent-p', report: '', auditor: 'agent-p', steward: 'agent-s'};
  for (const mode of ['off', 'report', 'blocking']) {
    const written = writeAuditor(saved, {...readAuditSetting(saved), mode});
    assert.equal(written.auditor, 'agent-p');
    assert.equal(written.steward, 'agent-s');
    assert.equal(written.prebuild, mode === 'blocking' ? 'agent-p' : '');
    assert.equal(written.report, mode === 'report' ? 'agent-p' : '');
  }
  // No auditor saved: the built-in one is written.
  assert.equal(writeAuditor({}, {...readAuditSetting({}), mode: 'report'}).report, 'build_auditor');
});
