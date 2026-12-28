// Rust owns effective access. These controls edit one layer and display its live result.
const title = mode => ({ off: 'Off', deny: 'Off', require_approval: 'Require approval', allow: 'Allow' })[mode] || mode;
// The catalog groups of outside services (shops, messaging, customer lists, office suites, social
// networks, banks, issue trackers). Entries in other groups (System, Memory, Core, ...) can be
// marked pending while the engine itself does the work, so only these groups are judged here.
const SERVICE_GROUPS = new Set(['Commerce', 'Communication', 'CRM', 'Developer', 'Payments', 'Productivity', 'Social']);
// A connected service with no working code yet: listed (pending or placeholder), not installed and
// no tool the app can run. Pages say so and offer no switch to turn it on.
export function notYetAvailable(record) {
  return SERVICE_GROUPS.has(record.group) && ['pending', 'placeholder'].includes(record.readiness) &&
    record.installed === false && !(record.tools || []).some(tool => tool.supported !== false);
}
/** Why an ability's name is red in the list, in a few words; '' for one that works. */
export function unfinishedReason(record) {
  const tools = record.tools || [], missing = tools.filter(tool => tool.supported === false).length;
  const none = missing > 0 && missing === tools.length;
  if (['pending', 'placeholder', 'partial'].includes(record.readiness)) {
    if (none || record.readiness === 'placeholder' || notYetAvailable(record)) return 'Not available yet';
    // Pending with nothing missing: the engine may do its work already, so this says only what the catalog does.
    return missing || record.readiness === 'partial' ? 'Some of its tools aren’t available yet' : 'Marked as unfinished';
  }
  if (none || record.installed === false) return 'Not available right now';
  return missing ? 'Some of its tools aren’t available right now' : '';
}
/** Why a tool's name is red, or '' for one that can run. */
export function toolMissingReason(ability, tool) {
  if (tool.supported !== false) return '';
  return ['pending', 'placeholder', 'partial'].includes(ability.readiness) ? 'Not available yet' : 'Not available right now';
}
