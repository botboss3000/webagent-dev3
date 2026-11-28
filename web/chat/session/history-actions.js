// Undo and fork from a message (the gutter's two history actions). Undo rewinds the conversation
// to before the message, after the viewer confirms, and returns its text to the composer; fork
// copies the conversation up to the message into a new session and opens it. Each request carries
// the transcript's newest seq and a durable key, so a repeated press or a retry after a lost
// answer cannot act twice or on a changed history.
import { confirmUndo } from '../gutter/confirm-undo.js';

export function createHistoryActions({ client, keys, composer, getSession, getLastSeq, reopen, openSession, note }) {
  const pendingByAction = new Map();
  let busy = false;
  const input = () => composer.querySelector('.composer-input');
  const setInput = (text) => {
    const field = input();
    if (!field) return;
    field.value = text;
    field.dispatchEvent(new Event('input', { bubbles: true }));
  };
  async function run(kind, message) {
    if (busy) return;
    const sid = getSession();
    const draft = input()?.value || '';
    busy = true;
    const actionKey = `${sid}:${kind}:${message.id}`;
    try {
      const choice = kind === 'undo' ? await confirmUndo(!!draft.trim()) : null;
      if (kind === 'undo' && choice === null) return;
      if (sid !== getSession()) return;
      let pending = pendingByAction.get(actionKey);
      if (!pending) {
        const last = getLastSeq();
        const receipt = `history:${sid}:${kind}:${message.id}:${last}`;
        pending = { receipt, body: { message_id: message.id, expected_last_seq: last, client_request_id: keys.keyId(receipt) }, result: null, applied: false };
        pendingByAction.set(actionKey, pending);
      }
      const execute = () => client[kind](sid, pending.body);
      if (!pending.result) {
        // A lost answer is retried once with the same key; the server replays its receipt.
        try { pending.result = await execute(); } catch (error) { if (error.status) throw error; pending.result = await execute(); }
      }
      const data = pending.result;
      if (sid !== getSession()) return;
      if (kind === 'undo') {
        if (!pending.applied && choice !== 'keep') {
          const text = typeof data.text === 'string' ? data.text : '';
          const current = input()?.value || '';
          setInput(choice === 'append' || current !== draft ? [current, text].filter(Boolean).join('\n') : text);
        }
        pending.applied = true;
        await reopen();
        note('Messages undone');
      } else {
        await openSession(data.session_id);
        note('Conversation forked');
      }
      pendingByAction.delete(actionKey);
      keys.forgetKey(pending.receipt);
    } catch (error) {
      // A refused request is not retried by a later press; a lost one keeps its key.
      if (error.status >= 400 && error.status < 500 && !pendingByAction.get(actionKey)?.result) {
        const pending = pendingByAction.get(actionKey);
        if (pending) keys.forgetKey(pending.receipt);
        pendingByAction.delete(actionKey);
      }
      note(error.message || 'Conversation action failed');
    } finally { busy = false; }
  }
  return { run };
}
