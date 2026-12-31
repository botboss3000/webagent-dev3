// The agent's tool result settings, formerly Identity → Duplicate tool results and Lifetime/budget retention,
// now rows of the Abilities page's "Tool settings and runtime" card. Duplicate tool results is one identity
// switch that waits in the page's draft; lifetime/budget retention is still being built, so its saved values
// only show, read-only.
import { createConfigList, createNumberRow, createSelectRow, createToggleRow } from '../../../components/config-rows/config-rows.js';
import { saveIdentity } from '../agent-models/identity-save.js';
import { makeRowExpandable } from './rows.js';

const SCOPES = [['selected', 'Selected tools'], ['all_eligible', 'All eligible read tools']];
const LIMITS = [
  ['lifetime_calls', 'Lifetime in model calls', 1, 1000, 'How many model calls an ordinary result stays in context before it is shortened.'],
  ['ordinary_chars', 'Ordinary result characters', 1024, 262144, 'The most an ordinary eligible result keeps.'],
  ['promoted_chars', 'Promoted result characters', 1024, 262144, 'The most a result keeps when it was promoted by hand or used for an edit.'],
];
const OPTIONS = [
  ['refresh_on_recall', 'Refresh lifetime when recalled', 'A successful recall starts the lifetime again.'],
  ['promote_on_edit', 'Promote results used for edits', 'Results a successful edit used keep the promoted size.'],
];

/** The two rows, in `list`. `results` is createToolResults's. */
export function addToolResultRows(list, results) {
  const { identity, known } = results;
  const repeats = createToggleRow(list, { title: 'Duplicate tool results', value: results.leavesOut(), disabled: !known,
    hint: known ? 'A result that is exactly the same as an earlier one points to it instead of being sent again, for tools set to “Suppress identical results”. The same on every level.'
      : 'Not available until the app is updated.' });
  Object.assign(repeats.row.dataset, { draftKey: 'results/duplicates', draftFit: 'row' });
  repeats.control.id = 'tool-result-deduplication-enabled';
  // The runtime card saves on `change`; this switch is the identity's, so it goes to the draft instead.
  repeats.control.addEventListener('change', event => { event.stopPropagation(); results.set(repeats.control.checked); });
  const policy = identity.tool_output_policy || identity.tool_output_defaults || {};
  const limits = createToggleRow(list, { title: 'Lifetime/budget retention', value: !known && policy.enabled === true, disabled: true,
    hint: known ? 'Being built, so it is off. It will shorten results that are old or large. Press to see the saved values.'
      : 'These saved values don’t change what the app does until it is updated.' });
  limits.control.id = 'tool-output-enabled';
  makeRowExpandable(limits.row, { load: () => [savedLimits(policy, identity.tool_output_eligible_tools || [])] });
}

// The saved lifetime and budget values, all read-only.
function savedLimits(policy, eligible) {
  const host = document.createElement('div');
  const list = createConfigList(host, { label: 'Lifetime and budget settings', plain: true });
  const off = { disabled: true, hover: false }, scope = policy.scope || 'all_eligible';
  createSelectRow(list, { title: 'Retention scope', hint: 'The read tools whose older results can be shortened.', options: SCOPES, value: scope, ...off });
  if (scope === 'selected') for (const name of eligible) createToggleRow(list, { title: name, value: (policy.tools || []).includes(name), ...off });
  for (const [key, title, min, max, hint] of LIMITS) createNumberRow(list, { title, hint, value: policy[key], min, max, ...off });
  for (const [key, title, hint] of OPTIONS) createToggleRow(list, { title, hint, value: policy[key] === true, ...off });
  return host;
}

/**
 * The duplicate tool results switch as a part of the page's draft (draft.js takeResults): `changes()`, `save()`
 * (PUT /models/agents/<id>/identity with only `tool_result_deduplication`), `reset()`. Null without an identity.
 * `known` is false while the server does not report the switch.
 */
export function createToolResults(request, path, identity) {
  if (!identity) return null;
  const known = typeof identity.tool_result_deduplication?.enabled === 'boolean';
  let saved = known && identity.tool_result_deduplication.enabled, now = saved;
  const part = {
    identity, known,
    leavesOut: () => now,
    set(next) { now = next; part.onChange(); },
    onChange: () => {},
    changes: () => now === saved ? [] : [{ key: 'duplicates', label: 'Duplicate tool results → ' + (now ? 'on' : 'off'), undo: () => { now = saved; } }],
    async save() {
      if (now === saved) return;
      const sent = now;
      await saveIdentity(request, path, () => ({ tool_result_deduplication: { enabled: sent } }));
      saved = sent;
    },
    reset() { now = saved; },
  };
  return part;
}
