// What an agent may do in the person's own browser (own-levels.js), without the page: the tools with
// their ceilings, the modes a row offers, and a policy with one choice changed.
export const TOOLS = [
  ['browser_read', 'Read pages', 'Allow'],
  ['browser_input', 'Click and type', 'Ask'],
  ['browser_sign_in', 'Sign in', 'Off'],
  ['browser_test', 'Developer tests', 'Off'],
  ['browser_record', 'Recording', 'Off'],
];
const MODES = [['allow', 'Allow'], ['require_approval', 'Ask first'], ['off', 'Off']];

/** Whether the Browser setting lets the agent use the person's own browser. */
export function usesOwn(setting) {
  return ['own', 'both', 'own_server'].includes(setting);
}

/** The modes a row offers: sign-in is Off only until the own browser can sign in. */
export function modesFor(tool) {
  return tool === 'browser_sign_in' ? MODES.filter(([mode]) => mode === 'off') : MODES;
}

/** The policy with own_<tool> set to `mode`, or removed for the default. */
export function withOwnMode(policy, tool, mode) {
  const next = structuredClone(policy || {});
  next.tool_permissions ||= {};
  if (mode) next.tool_permissions['own_' + tool] = mode;
  else delete next.tool_permissions['own_' + tool];
  return next;
}
