import assert from 'node:assert/strict';
import test from 'node:test';
import { ADVICE_MIN_DECISIONS, advancedPolicyItem, everyoneLine, repeatLines } from './advanced-policies.js';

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

test('a guarded tool shows the viewer\'s repeat counts', () => {
  const repeats = { held: 3, low: 0, asked: 2, approved: 1, declined: 1, expired: 0 };
  const text = advancedPolicyItem({ repeat_risk: 'high' }, repeats).lines.join('\n');
  assert.match(text, /Your repeats of this tool so far: 3 held; 2 sent for your approval: 1 approved, 1 declined, 0 expired\./);
  assert.match(advancedPolicyItem({ repeat_risk: 'high' }, {}).lines.join('\n'), /so far: none/);
  // No counts read (an older server or a failed read): no line at all.
  assert.doesNotMatch(advancedPolicyItem({ repeat_risk: 'high' }).lines.join('\n'), /so far/);
  // An unguarded tool is never held, so it shows no counts.
  assert.doesNotMatch(advancedPolicyItem({ repeat_risk: 'none' }, repeats).lines.join('\n'), /so far/);
});

test('repeat advice needs enough decisions and points the right way', () => {
  const few = repeatLines({ asked: ADVICE_MIN_DECISIONS - 1, approved: ADVICE_MIN_DECISIONS - 1 });
  assert.equal(few.length, 1);
  const allApproved = repeatLines({ asked: ADVICE_MIN_DECISIONS, approved: ADVICE_MIN_DECISIONS }).join('\n');
  assert.match(allApproved, /Low risk \(no approval\) may fit/);
  const mostRefused = repeatLines({ asked: 6, approved: 1, declined: 3, expired: 2 }).join('\n');
  assert.match(mostRefused, /clearer hint/);
  const mixed = repeatLines({ asked: 6, approved: 3, declined: 3 });
  assert.equal(mixed.length, 1);
  const lowOnly = repeatLines({ low: 4 }).join('\n');
  assert.match(lowOnly, /0 held; 4 run as low-risk repeats\./);
});

test('an administrator sees every user\'s totals per window, small groups hidden', () => {
  const week = { repeat_held: 4, repeat_low: 0, repeat_asked: 3, repeat_approved: 2, repeat_declined: 1,
    repeat_expired: 0, saved: 6, people: 5 };
  assert.equal(everyoneLine('7', week),
    'All users, last 7 whole days (5 people): 4 held; 3 sent for approval: 2 approved, 1 declined, 0 expired; 6 let through by a saved approval.');
  assert.equal(everyoneLine('30', { hidden: true }),
    'All users, last 30 whole days: not shown, too few other people used it (fewer than 3).');
  assert.equal(everyoneLine('7', null), 'All users, last 7 whole days: not used.');
  const text = advancedPolicyItem({ repeat_risk: 'high' }, {},
    { 7: week, 30: { hidden: true }, updated_at: 1798000000 }).lines.join('\n');
  assert.match(text, /so far: none/);
  assert.match(text, /last 7 whole days \(5 people\)/);
  assert.match(text, /last 30 whole days: not shown/);
  assert.match(text, /updated hourly; last update /);
  assert.doesNotMatch(text, /could not be read/);
  const failed = repeatLines({}, { 7: null, 30: null, updated_at: 1, failed_accounts: 2 }).join('\n');
  assert.match(failed, /2 accounts could not be read at the last update/);
  // Before the first collection: one line saying so, no window lines.
  const first = repeatLines({}, { 7: null, 30: null, updated_at: null }).join('\n');
  assert.match(first, /not collected yet/);
  assert.doesNotMatch(first, /whole days:/);
  // Without `everyone` (a non-administrator) there are no all-user lines.
  assert.doesNotMatch(advancedPolicyItem({ repeat_risk: 'high' }, {}).lines.join('\n'), /All users/);
});

test('advice uses every user\'s 30 days when shown, else the viewer\'s own counts', () => {
  const own = { asked: 6, approved: 6 };
  const mostlyDeclined = { repeat_asked: 10, repeat_approved: 2, repeat_declined: 6, repeat_expired: 2, people: 4 };
  const wide = repeatLines(own, { 7: null, 30: mostlyDeclined, updated_at: 1 }).join('\n');
  assert.match(wide, /clearer hint/);
  assert.doesNotMatch(wide, /Low risk \(no approval\) may fit/);
  const hidden = repeatLines(own, { 7: null, 30: { hidden: true }, updated_at: 1 }).join('\n');
  assert.match(hidden, /Low risk \(no approval\) may fit/);
});
