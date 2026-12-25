// The Build Auditor's part of config/system/build-audit.json: one agent and what it does (docs/build-audit.md, 8.1).

/** The choices, in order: [value, title, hint]. */
export const AUDIT_MODES = [
  ['off', 'Off', 'No release is judged. The agent stays chosen.'],
  ['report', 'Report only', 'Every release is judged and the verdict recorded. No release waits.'],
  ['blocking', 'Blocking', 'A proven fault holds the release until it is fixed, withdrawn or allowed by you. Access, payment and deletion changes also wait when no verdict came.']
];
const id = value => typeof value === 'string' ? value : '';

/** The agent and the choice a saved setting stands for. The agent is the active key's, `auditor` only while Off;
    Blocking wins when both keys are set. */
export function readAuditor(config) {
  const {prebuild, report, auditor} = config || {};
  return {agent: id(prebuild) || id(report) || id(auditor), mode: id(prebuild) ? 'blocking' : id(report) ? 'report' : 'off'};
}

/** The whole setting for one choice. Without an agent it is always Off. The retired post-build roles are left out:
    the server ignores them (docs/build-audit.md, 8.1). */
export function writeAuditor(config, {auditor, mode, docs, steward}) {
  const agent = id(auditor), active = agent ? mode : 'off';
  return {...(typeof config?._instructions === 'string' ? {_instructions: config._instructions} : {}),
    prebuild: active === 'blocking' ? agent : '', docs: id(docs), steward: id(steward),
    report: active === 'report' ? agent : '', auditor: agent};
}
