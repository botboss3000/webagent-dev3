// Why the browser's worker had to start again, in words that are true for each cause (client.js).

/** What the worker was in when it stopped answering, as it last said (`at` in worker.js). */
const DOING = { page: 'running the page’s own scripts and layout', draw: 'drawing the page' };

/**
 * `how`: `stuck` (no answer for `ms`), `engine` (the engine threw `text`) or `worker` (the worker itself failed with
 * `text`). `doing` and `since`: the step it was in and how long that took so far.
 */
export function endedText({ how, text = '', ms = 0, doing = '', since = 0 }) {
  const seconds = (time) => Math.max(1, Math.round(time / 1000));
  const detail = String(text).replace(/\s+/g, ' ').trim().slice(0, 160);
  if (how !== 'stuck') return `The browser itself failed${detail ? ` (${detail})` : ''}, so the browser was restarted.`;
  const step = DOING[doing] ? `; it was ${DOING[doing]} for ${seconds(since)} seconds` : '';
  return `The website kept the browser busy and it gave no answer for ${seconds(ms)} seconds${step}, so the browser was restarted.`;
}
