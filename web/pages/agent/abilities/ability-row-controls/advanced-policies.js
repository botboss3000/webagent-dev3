// Menu item for a tool's fixed runtime safeguards (repeat guard and uncertain outcomes).
// Pure so it can be tested without a DOM; the menu renders lines with textContent.
export function advancedPolicyItem(policies) {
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
  lines.push('Interrupted or unknown result: reported to the agent as uncertain; the call is never re-run automatically.');
  if (policies.applies_in_auto && risk !== 'none' && risk !== 'low') lines.push('Auto mode: a high-risk repeat still needs your approval.');
  if (policies.build_finish === 'reconcile_existing_job') {
    lines.push('Build finish: reconciles the existing job and returns its result; do not submit finish again.');
  }
  return { disclosure: true, label: 'Advanced policies', lines,
    note: "Fixed runtime safeguards. Permission settings do not override them. Edit the tool's repeat_guard in its tool.json to change them." };
}
