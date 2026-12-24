// Rust owns effective access. These controls edit one layer and display its live result.
const title = mode => ({ off: 'Off', deny: 'Off', require_approval: 'Require approval', allow: 'Allow' })[mode] || mode;
// Readiness describes the port, independently of the current caller's permission.
export function readinessLabel(record) {
  if (record.readiness === 'partial') return 'Partial port: compiled tools available; remaining tools pending';
  if (record.readiness === 'ready' || record.ready === true) return 'Ready';
  return notYetAvailable(record) ? 'Not available yet' : 'Pending port';
}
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
export function effectiveLabel(record) {
  const effective = record.effective || {};
  const permission = effective.permission || record.permission;
  const reason = effective.reason || record.reason;
  return [permission ? title(permission) : '', reason || (record.available === false ? 'Unavailable' : '')]
    .filter(Boolean).join(' · ');
}
