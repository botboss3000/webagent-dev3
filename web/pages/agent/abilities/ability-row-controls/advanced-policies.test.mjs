import assert from 'node:assert/strict';
import test from 'node:test';
import { advancedPolicyItem } from './advanced-policies.js';

test('a write tool shows its repeat risk, hint and warning', () => {
  const item = advancedPolicyItem({ uncertain_outcome: 'returned_to_agent', repeat_risk: 'high',
    repeat_hint: 'read the file first', repeat_warning: 'may write twice', applies_in_auto: true });
  assert.equal(item.disclosure, true);
  assert.equal(item.label, 'Advanced policies');
  const text = item.lines.join('\n');
  assert.match(text, /High risk/);
  assert.match(text, /read the file first/);
  assert.match(text, /may write twice/);
});

test('low risk without hint text (non-manager view) still renders', () => {
  const item = advancedPolicyItem({ repeat_risk: 'low' });
  assert.match(item.lines.join('\n'), /Low risk/);
  assert.doesNotMatch(item.lines.join('\n'), /told to check/);
});

test('reads have no panel', () => {
  assert.equal(advancedPolicyItem(null), null);
});

test('an unguarded write is not shown as high risk', () => {
  const text = advancedPolicyItem({ repeat_risk: 'none' }).lines.join('\n');
  assert.match(text, /not guarded/);
  assert.doesNotMatch(text, /High risk/);
});

test('the repeat approval text shows only where a repeat needs approval', () => {
  const warning = 'may write twice';
  for (const risk of ['none', 'low']) {
    const text = advancedPolicyItem({ repeat_risk: risk, repeat_warning: warning }).lines.join('\n');
    assert.doesNotMatch(text, /approve a repeat/);
  }
  const guarded = advancedPolicyItem({ repeat_risk: 'high', repeat_warning: warning }).lines.join('\n');
  assert.match(guarded, /What you are shown when asked to approve a repeat: may write twice/);
});
