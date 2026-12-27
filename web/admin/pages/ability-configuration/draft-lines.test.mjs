import test from 'node:test';
import assert from 'node:assert/strict';
import { countLines, draftLines, subjectOf } from './draft-lines.js';

const names = new Map([['web_access', 'Web Access'], ['Web', 'Web']]);
const TOOL = 'abilities/Web/web_access/tools/web_fetch/web_fetch.tool.json';
const file = value => ({ exists: true, content: JSON.stringify(value) });
const draft = value => ({ content: JSON.stringify(value) });

test('each file is named by what it belongs to', () => {
  assert.equal(subjectOf(TOOL, names), 'Web Access › web_fetch');
  assert.equal(subjectOf('abilities/Web/web_access/tools/web_fetch/web_fetch.skill.md', names), 'Web Access › web_fetch guidance');
  assert.equal(subjectOf('abilities/Web/web_access/skills/web_access.skill.md', names), 'Web Access guidance');
  assert.equal(subjectOf('abilities/Web/web_access/skills/deep_search.skill.md', names), 'Web Access › deep search guidance');
  assert.equal(subjectOf('abilities/Web/_group.json', names), 'Web group');
  assert.equal(subjectOf('abilities/Web/web_access/web_access.json', names), 'Web Access');
});

test('a JSON file has one line per setting, and each takes back only its own change', () => {
  const before = { effect: 'read', default_policy: { member: 'deny' }, parameters: { properties: { url: { maxLength: 100 } } }, description: 'x'.repeat(80) };
  const after = { effect: 'read', default_policy: { member: 'require_approval', visitor: 'allow' }, parameters: { properties: { url: { maxLength: 200 } } }, description: 'y'.repeat(80) };
  const lines = draftLines(TOOL, draft(after), file(before), names);
  assert.deepEqual(lines.map(line => line.label), [
    'Web Access › web_fetch: default access, member off → require approval',
    'Web Access › web_fetch: default access, visitor not set → allow',
    'Web Access › web_fetch: url, max length 100 → 200',
    'Web Access › web_fetch: description changed',
  ]);
  const left = JSON.parse(lines[1].without.content);
  assert.deepEqual(left, { ...after, default_policy: { member: 'require_approval' } });
  assert.deepEqual(draftLines(TOOL, draft({ ...before, effect: 'write' }), file(before), names),
    [{ key: 'effect', label: 'Web Access › web_fetch: effect read → write', without: null }], 'the last change leaves no draft');
});

test('other files have one line with how much changed', () => {
  const path = 'abilities/Web/web_access/skills/web_access.skill.md', now = { exists: true, content: 'a\nb\nc\n' };
  const label = content => draftLines(path, { content }, now, names)[0].label;
  assert.equal(label('a\nx\ny\nc\n'), 'Web Access guidance: 2 lines added, 1 removed');
  assert.equal(label('a\nb\nc\nd\n'), 'Web Access guidance: 1 line added');
  assert.equal(label('a\n'), 'Web Access guidance: 2 lines removed');
  assert.equal(draftLines(path, { delete: true }, now, names)[0].label, 'Web Access guidance: removed');
  assert.equal(draftLines(path, { content: 'a' }, { exists: false }, names)[0].label, 'Web Access guidance: added');
  assert.equal(draftLines(path, { content: 'a' }, null, names)[0].label, 'Web Access guidance: changed');
  assert.deepEqual(countLines('a\nb\nc', 'c\na\nb'), { added: 1, removed: 1 });
});
