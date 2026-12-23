// The run-activity control: the area above the composer that follows the session's newest run.
// Its `states` setting (chat-footer.json) maps each run state to the child controls shown then:
// `progress` (the run's progress note) and `suggestions` (next prompts the user can send with one
// click). `failed_prompts` are the fixed prompts offered after a failed or stopped run.
// web/chat/session/progress.js fills the children and sets the control's data-state.

export const STATES = ['running', 'completed', 'failed'];
export const DEFAULT_STATES = { running: ['progress'], completed: ['suggestions'], failed: ['suggestions'] };
export const DEFAULT_FAILED_PROMPTS = ['Retry', 'Continue'];
const CHILDREN = { progress: 'composer-progress-slot', suggestions: 'composer-suggestions-slot' };
const FINISHED_OK = new Set(['completed']);
const FINISHED_BAD = new Set(['failed', 'stopped', 'cancelled', 'rejected', 'unavailable']);

/* Plain non-empty prompts, at most three, each at most 200 characters. */
function prompts(list, fallback) {
  if (!Array.isArray(list)) return fallback;
  return list.filter((text) => typeof text === 'string' && text.trim() && text.length <= 200).slice(0, 3);
}

export function create(settings = {}) {
  const box = document.createElement('div');
  box.className = 'composer-run-activity';
  const states = settings.states && typeof settings.states === 'object' ? settings.states : DEFAULT_STATES;
  for (const [id, className] of Object.entries(CHILDREN)) {
    const shown = STATES.filter((state) => Array.isArray(states[state]) && states[state].includes(id));
    if (!shown.length) continue;
    const slot = document.createElement('div');
    slot.className = className;
    slot.dataset.shownIn = shown.join(' ');
    box.append(slot);
  }
  box.dataset.failedPrompts = JSON.stringify(prompts(settings.failed_prompts, DEFAULT_FAILED_PROMPTS));
  return box;
}

/** The control's state for a session's runs: `running` while one is live (or a note such as
 * "Sending…" shows), else the newest finished run's outcome, or '' before any run. */
export function activityState(runs, isLive, noting = false) {
  if (noting || runs.some((run) => isLive(run))) return 'running';
  const newest = newestRun(runs);
  if (!newest) return '';
  if (FINISHED_OK.has(newest.status)) return 'completed';
  return FINISHED_BAD.has(newest.status) ? 'failed' : '';
}

/** The session's last started run, or null. The list comes newest update first, and an older run
 * may still be saved (its late status) after a newer one starts, so the start time decides. */
export function newestRun(runs) {
  let newest = null;
  for (const run of runs) if (!newest || (run.created_at || 0) > (newest.created_at || 0)) newest = run;
  return newest;
}

/** One suggestion as a button; session.js sends its text on a click. */
export function suggestionChip(text) {
  const chip = Object.assign(document.createElement('button'), { type: 'button', className: 'composer-suggestion', textContent: text, title: text });
  chip.dataset.prompt = text;
  chip.dataset.press = 'wide';
  return chip;
}

/** The prompts a state offers: the newest run's suggestions after a completed run, the fixed
 * prompts after a failed one, none otherwise. */
export function promptsFor(state, runs, failedPrompts = DEFAULT_FAILED_PROMPTS) {
  if (state === 'completed') return prompts(newestRun(runs)?.suggestions, []);
  if (state === 'failed') return prompts(failedPrompts, DEFAULT_FAILED_PROMPTS);
  return [];
}
