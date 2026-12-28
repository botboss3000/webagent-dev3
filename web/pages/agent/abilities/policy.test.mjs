// Why an ability's name is red: the words under it.
import test from 'node:test';
import assert from 'node:assert/strict';
import { toolMissingReason, unfinishedReason } from './policy.js';

const tool = supported => ({ supported });

test('a red name says why, and one that works says nothing', () => {
  const cases = [
    [{ readiness: 'ready', installed: true, tools: [tool(true)] }, ''],
    [{ readiness: 'ready', installed: true, tools: [tool(true), tool(false)] }, 'Some of its tools aren’t available right now'],
    [{ readiness: 'ready', installed: true, tools: [tool(false)] }, 'Not available right now'],
    [{ readiness: 'ready', installed: false, tools: [] }, 'Not available right now'],
    [{ readiness: 'pending', group: 'Web', installed: false, tools: [tool(false), tool(false)] }, 'Not available yet'],
    [{ readiness: 'pending', group: 'Social', installed: false, tools: [] }, 'Not available yet'],
    [{ readiness: 'placeholder', group: 'CRM', installed: false, tools: [] }, 'Not available yet'],
    [{ readiness: 'partial', installed: true, tools: [tool(true), tool(false)] }, 'Some of its tools aren’t available yet'],
    [{ readiness: 'pending', group: 'System', installed: false, tools: [] }, 'Marked as unfinished'],
  ];
  for (const [record, reason] of cases) assert.equal(unfinishedReason(record), reason, JSON.stringify(record));
});

test('a red tool says why too', () => {
  assert.equal(toolMissingReason({ readiness: 'pending' }, tool(false)), 'Not available yet');
  assert.equal(toolMissingReason({ readiness: 'ready' }, tool(false)), 'Not available right now');
  assert.equal(toolMissingReason({ readiness: 'pending' }, tool(true)), '');
});
