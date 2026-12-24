// Undo rewinds the conversation, so it asks first. When the composer already holds text, the
// choices also say what becomes of the undone message: replace it, keep it, or add to it. When
// work is still running (or `blocked` names what the server found), the confirm button stops it
// first: "Stop and undo".
// doc: message-policy#stop-and-undo
import { choiceDialog } from '../../components/confirm-dialog/confirm-dialog.js';

/** Resolves 'replace' | 'keep' | 'append', or null when cancelled. */
export function confirmUndo(hasDraft, { stop = false, blocked = '' } = {}) {
  return choiceDialog({
    title: 'Undo this message and all later messages?',
    text: [
      'This changes conversation history; external tool effects remain.',
      blocked,
      stop && 'Work is still running. Stop and undo first stops the reply, sub-agents, queued messages and background tasks (broker builds keep building quietly). A write that was in progress may already have happened; anything finishing after the stop is shown but not given to the agent.',
      hasDraft && 'The composer already has text. Choose how to return the undone message.',
    ].filter(Boolean).join('\n\n'),
    choices: hasDraft
      ? [[stop ? 'Stop, clear & replace' : 'Clear & replace', 'replace'], ['Keep current', 'keep'], ['Append', 'append']]
      : [[stop ? 'Stop and undo' : 'Undo', 'replace']],
    danger: stop,
    // The agent's chat look paints this class (components/appearance/chat-look.js).
    className: 'message-confirm',
  });
}
