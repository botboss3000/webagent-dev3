'use strict';

// What a pushed look change should do now, as a pure decision so it can be tested without a
// browser. The chat mount asks this when the stream says its look moved (event: config_updated)
// and schedules the repaint only for `wait`.
//
//   ignore  the version is the one already painted, or pushes are off
//   defer   the tab is hidden or a draft is being typed: the existing focus check repaints
//   busy    a repaint is already scheduled: one is enough
//   wait    repaint after `jitter_ms` at most (0 repaints at once)
export function lookAction({version, painted, liveUpdate, hidden = false, draft = false, waiting = false}) {
  if (!version || version === painted) return {action: 'ignore'};
  if (liveUpdate?.enabled === false) return {action: 'ignore'};
  if (waiting) return {action: 'busy'};
  if (hidden || draft) return {action: 'defer'};
  const jitter = Math.max(0, Math.min(30000, Number(liveUpdate?.jitter_ms ?? 5000) || 0));
  return {action: 'wait', jitter_ms: jitter};
}
