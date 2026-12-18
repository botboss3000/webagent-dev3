import test from 'node:test';
import assert from 'node:assert/strict';
import {fillPlanSlot} from './tasks-chip.js';

// The expand list fills a lazy slot only once, so a collapsed plan must keep its card to show it on reopening.
test('a plan row keeps its card after collapsing', () => {
  const slot = {children: [], replaceChildren(...nodes) { this.children = nodes; }};
  const onExpand = fillPlanSlot(row => 'card:' + row.id);
  const item = {row: {id: 'plan-1'}};
  onExpand(item, true, slot);
  assert.deepEqual(slot.children, ['card:plan-1']);
  onExpand(item, false, slot);
  assert.deepEqual(slot.children, ['card:plan-1']);
});
