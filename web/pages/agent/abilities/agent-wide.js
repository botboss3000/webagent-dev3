// The agent-wide tool map, as live access reads it: the tool's own entry, else "*".
const OFF = ['off', 'deny'];
export const agentWideOff = (tools, name) => OFF.includes((tools || {})[name] ?? (tools || {})['*']);
/** The agent-wide map with `name` turned back on: its own Off removed, or an "auto" entry when "*" is off. */
export function toolOnForAgent(tools, name) {
  const next = { ...(tools || {}) };
  delete next[name];
  if (OFF.includes(next['*'])) next[name] = 'auto';
  return next;
}
