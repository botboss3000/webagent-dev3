// The control registry: the one place that maps a control id (as named in chat config) to the
// module that implements it. Surfaces (composer, header, ...) resolve ids through here so a
// control can be placed by config in any surface that knows how to lay it out.

const CONTROLS = {
  input: () => import('./input/input.js'),
  attach: () => import('./attach/attach.js'),
  mode: () => import('./mode/mode.js'),
  browser: () => import('./browser/browser.js'),
  models: () => import('./models/models.js'),
  'chat-options': () => import('./chat-options/chat-options.js'),
  'context-summary': () => import('./context-summary/context-summary.js'),
  'chat-configurator': () => import('./chat-configurator/chat-configurator.js'),
  stop: () => import('./stop/stop.js'),
  mic: () => import('./mic/mic.js'),
  send: () => import('./send/send.js'),
  progress: () => import('./progress/progress.js'),
  'run-activity': () => import('./run-activity/run-activity.js'),
  sidebar: () => import('./sidebar/sidebar.js'),
  'session-title': () => import('./session-title/session-title.js'),
  details: () => import('./details/details.js'),
  'sub-agents': () => import('./details/details.js').then((m) => m.sectionControl('sub-agents')),
  'tasks': () => import('./details/details.js').then((m) => m.sectionControl('tasks')),
  'issues': () => import('./details/details.js').then((m) => m.sectionControl('issues')),
  'builds': () => import('./details/details.js').then((m) => m.sectionControl('builds')),
  'artifacts': () => import('./details/details.js').then((m) => m.sectionControl('artifacts')),
  'actions': () => import('./details/details.js').then((m) => m.sectionControl('actions')),
  'main-notes': () => import('./details/details.js').then((m) => m.sectionControl('main-notes')),
  'agent-details': () => import('./agent-details/agent-details.js'),
  // The name and the avatar as two controls, from before agent-details: saved headers still place them.
  'agent-name': () => import('./agent-name/agent-name.js'),
  'new-session': () => import('./new-session/new-session.js'),
  'session-button': () => import('./session-button/session-button.js'),
  // Old id of session-button, kept so saved overlays that name it still get the button.
  'session-shelf': () => import('./session-button/session-button.js'),
  share: () => import('./share/share.js'),
  'request-help': () => import('./request-help/request-help.js'),
  people: () => import('./people/people.js'),
  'agent-avatar': () => import('./agent-avatar/agent-avatar.js'),
  'window-grip': () => import('./window/window.js').then((m) => ({ create: () => m.createWindowControl('grip') })),
  'window-minimize': () => import('./window/window.js').then((m) => ({ create: () => m.createWindowControl('minimize') })),
  'window-close': () => import('./window/window.js').then((m) => ({ create: () => m.createWindowControl('close') })),
  'window-dock': () => import('./window/window.js').then((m) => ({ create: () => m.createWindowControl('dock') })),
};

/** Loads a control module by id, or null when the id is unknown or the module fails to load. */
export async function loadControl(id) {
  const load = CONTROLS[id];
  if (!load) return null;
  try {
    return await load();
  } catch {
    return null;
  }
}

/** Creates one control element from its id and config settings, or null when unavailable. */
export async function createControl(id, settings = {}) {
  if (settings.enabled === false) return null;
  const module = await loadControl(id);
  if (!module?.create) return null;
  try {
    return module.create(settings);
  } catch {
    return null;
  }
}
