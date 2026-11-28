// Undo and fork: both act on the conversation's history from this message. The work itself
// (requests, draft handling, reopening) is the session's `history` runner (session/history-actions.js).
import { iconButton } from '../controls.js';

/** `history` is { run(kind, message) } or null; without it the control is drawn disabled. */
export function historyAction(kind, message, history, { canWrite }) {
  const undo = kind === 'undo';
  const button = iconButton(undo ? 'Undo from this message' : 'Fork conversation at this message', undo ? 'undo' : 'fork', async (node) => {
    if (!history || !canWrite()) return;
    node.disabled = true;
    try { await history.run(kind, message); } finally { node.disabled = false; }
  });
  if (!history) button.disabled = true;
  return button;
}
