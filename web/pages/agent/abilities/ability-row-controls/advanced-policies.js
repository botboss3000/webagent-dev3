// Menu item for a tool's fixed runtime safeguards (repeat guard and uncertain outcomes).
// Pure so it can be tested without a DOM; the menu renders lines with textContent.

// Fewer repeat decisions than this give no advice about the tool's risk level.
export const ADVICE_MIN_DECISIONS = 5;

// The server hides an all-user total unless the people in it besides the administrator are
// none or at least this many (MIN_PEOPLE in crates/modules/storage/src/tool_use.rs).
const HIDDEN_BELOW = 3;

const number = (value) => Number(value) || 0;

function adviceLine(approved, refused) {
  if (approved + refused < ADVICE_MIN_DECISIONS) return null;
  if (refused === 0) return 'Every repeat sent for approval was approved: Low risk (no approval) may fit this tool.';
  if (refused > approved) return 'Most repeats sent for approval were declined: the agent repeats this tool when it should not, so a clearer hint about what to check first may help.';
  return null;
}

// When the totals were last collected (seconds since the epoch), in the viewer's time.
export function updatedText(seconds) {
  return new Date(Number(seconds) * 1000).toLocaleString([], { dateStyle: 'short', timeStyle: 'short' });
}

// One window of every user's totals for this tool (an `all_users` entry from
// GET /agents/{id}/tool-use, administrators only), as one line.
export function everyoneLine(days, entry) {
  const head = `All users, last ${days} whole days`;
  if (!entry) return `${head}: not used.`;
  if (entry.hidden) return `${head}: not shown, too few other people used it (fewer than ${HIDDEN_BELOW}).`;
  const n = (key) => number(entry[key]);
  const parts = [`${n('repeat_held')} held`];
  if (n('repeat_low')) parts.push(`${n('repeat_low')} run as low-risk repeats`);
  if (n('repeat_asked')) parts.push(`${n('repeat_asked')} sent for approval: ${n('repeat_approved')} approved, ${n('repeat_declined')} declined, ${n('repeat_expired')} expired`);
  if (n('saved')) parts.push(`${n('saved')} let through by a saved approval`);
  const people = n('people');
  return `${head} (${people} ${people === 1 ? 'person' : 'people'}): ${parts.join('; ')}.`;
}

// The viewer's own repeat counts for the tool (`repeats` from GET /agents/{id}/tool-use, added
// as each run ends), every user's totals for an administrator (`everyone`: the tool's entries
// for 7 and 30 days), and advice when the counts suggest a different risk level or hint. The
// advice uses every user's 30 days when shown, else the viewer's own counts.
export function repeatLines(repeats, everyone) {
  const lines = [];
  const own = repeats && typeof repeats === 'object' ? repeats : null;
  if (own) {
    const [held, low, asked, approved, declined, expired] =
      ['held', 'low', 'asked', 'approved', 'declined', 'expired'].map((key) => number(own[key]));
    if (!held && !low && !asked) lines.push('Your repeats of this tool so far: none.');
    else {
      const parts = [`${held} held`];
      if (low) parts.push(`${low} run as low-risk repeats`);
      if (asked) parts.push(`${asked} sent for your approval: ${approved} approved, ${declined} declined, ${expired} expired`);
      lines.push(`Your repeats of this tool so far: ${parts.join('; ')}.`);
    }
  }
  const all = everyone && typeof everyone === 'object' ? everyone : null;
  const collected = all && all.updated_at != null;
  if (all && !collected) lines.push('All users: not collected yet. Totals are collected hourly, the first time a few minutes after the app starts.');
  if (collected) {
    for (const days of ['7', '30']) lines.push(everyoneLine(days, all[days]));
    lines.push(`All-user totals count whole UTC days before today and are updated hourly; last update ${updatedText(all.updated_at)}.`);
    const failed = Number(all.failed_accounts) || 0;
    if (failed > 0) lines.push(`${failed} ${failed === 1 ? 'account' : 'accounts'} could not be read at the last update and will be tried again.`);
  }
  const wide = collected && all['30'] && !all['30'].hidden ? all['30'] : null;
  const advice = wide
    ? adviceLine(number(wide.repeat_approved), number(wide.repeat_declined) + number(wide.repeat_expired))
    : own && adviceLine(number(own.approved), number(own.declined) + number(own.expired));
  if (advice) lines.push(advice);
  return lines;
}

export function advancedPolicyItem(policies, repeats, everyone) {
  if (!policies || typeof policies !== 'object') return null;
  const risk = policies.repeat_risk;
  const lines = risk === 'none'
    ? ['Repeat of an identical call: not guarded; it runs like any other call.']
    : risk === 'low'
      ? ['Repeat of an identical call: Low risk.',
        'A repeat runs once the agent names the earlier call (_repeat_of); no approval.']
      : ['Repeat of an identical call: High risk.',
        "A repeat needs the agent's reason and your approval, in every execution mode."];
  if (policies.repeat_hint) lines.push(`What the agent is told to check first: ${policies.repeat_hint}`);
  // Only a high-risk repeat asks for approval (none and low run without one), so only it shows the approval text.
  if (policies.repeat_warning && risk !== 'none' && risk !== 'low') lines.push(`What you are shown when asked to approve a repeat: ${policies.repeat_warning}`);
  if (risk === 'low' || risk === 'high') lines.push(...repeatLines(repeats, everyone));
  lines.push('Interrupted or unknown result: reported to the agent as uncertain; the call is never re-run automatically.');
  if (policies.applies_in_auto && risk !== 'none' && risk !== 'low') lines.push('Auto mode: a high-risk repeat still needs your approval.');
  if (policies.build_finish === 'reconcile_existing_job') {
    lines.push('Build finish: reconciles the existing job and returns its result; do not submit finish again.');
  }
  return { disclosure: true, label: 'Advanced policies', lines,
    note: "Fixed runtime safeguards. Permission settings do not override them. Edit the tool's repeat_guard in its tool.json to change them." };
}
