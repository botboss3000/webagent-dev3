// Run states that keep a run going: the chat row, embed and site chat all treat these as live (docs/live-activity.md).
export const LIVE_RUN_STATUSES = Object.freeze(['running', 'queued', 'waiting_approval', 'waiting_gate', 'waiting_external', 'recovery', 'ready', 'resuming']);

/** Whether a run status is still live. */
export const isLiveRunStatus = status => LIVE_RUN_STATUSES.includes(status);
