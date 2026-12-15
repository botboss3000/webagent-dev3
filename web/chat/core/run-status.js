// Run states in which a run has not finished: the chat still belongs to it, so it shows as
// live and nothing may auto-post a new message into it. The one list for the session rows
// (controls/session-dropdown/row.js isLive), the website widget (embed/embed-app.js) and the
// app's corner chat (shell/site-chat.js); see docs/live-activity.md.
export const LIVE_RUN_STATUSES = new Set(['running', 'queued', 'waiting_approval', 'waiting_gate',
  'waiting_external', 'recovery', 'ready', 'resuming']);

/** Whether a run with `status` is still live. */
export const isLiveRunStatus = (status) => LIVE_RUN_STATUSES.has(status);
