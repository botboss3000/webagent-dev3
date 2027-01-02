// The Build Auditor's part of config/system/build-audit.json: which agent runs and what it does (docs/build-audit.md, 8.1).
// The Builds page only changes what it does; the agent ids stay as saved, and a setting with no auditor names `build_auditor`.

/** The built-in Build Auditor agent, named when a saved setting has no auditor. */
export const BUILD_AUDITOR = 'build_auditor';

/** The choices, in order: [value, title, hint]. */
export const AUDIT_MODES = [
  ['off', 'Off', 'No release is judged.'],
  ['report', 'Report only', 'Every release is judged and the verdict recorded. No release waits.'],
  ['blocking', 'Blocking', 'A proven fault holds the release until it is fixed, withdrawn or allowed by you. Changes to access, payment and deletion, and releases the audit sent back before, also wait when no verdict came.']
];
const id = value => typeof value === 'string' ? value : '';

/** The agent and the choice a saved setting stands for. The agent is the active key's, `auditor` only while Off;
    Blocking wins when both keys are set. */
export function readAuditor(config) {
  const {prebuild, report, auditor} = config || {};
  return {agent: id(prebuild) || id(report) || id(auditor), mode: id(prebuild) ? 'blocking' : id(report) ? 'report' : 'off'};
}

/** What the page shows and keeps of a saved setting: the mode, and the agent ids to write back unchanged
    (the Build Auditor falls back to `build_auditor` when none is saved; the Broker Steward stays as saved). */
export function readAuditSetting(config) {
  const {agent, mode} = readAuditor(config);
  return {auditor: agent || BUILD_AUDITOR, mode, steward: id(config?.steward)};
}

/** The whole setting for one choice. Without an agent it is always Off. The retired roles (post-build, second, docs) are left out:
    the server ignores them (docs/build-audit.md, 8.1). */
export function writeAuditor(config, {auditor, mode, steward}) {
  const agent = id(auditor), active = agent ? mode : 'off';
  return {...(typeof config?._instructions === 'string' ? {_instructions: config._instructions} : {}),
    prebuild: active === 'blocking' ? agent : '', steward: id(steward),
    report: active === 'report' ? agent : '', auditor: agent};
}
