// Undo and fork from a message (the gutter's two history actions). Undo rewinds the conversation
// to before the message, after the viewer confirms, and returns its text to the composer; fork
// copies the conversation up to the message into a new session and opens it. While work runs, or
// when the server refuses an undo because of it, the confirmation becomes "Stop and undo" and the
// request asks the server to stop that work first. Each request carries
// the transcript's newest seq and a durable key, so a repeated press or a retry after a lost
// answer cannot act twice or on a changed history.
import { confirmUndo } from '../gutter/confirm-undo.js';
import { toDisplayBullets } from '../core/composer-lists.js';
import { pointedIn } from '../core/pointed.js';

export function createHistoryActions({ client, keys, composer, getSession, getLastSeq, reopen, openSession, note, isBusy = () => false }) {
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
      let stop = kind === 'undo' && isBusy();
      let choice = kind === 'undo' ? await confirmUndo(!!draft.trim(), { stop, from: input() }) : null;
      if (kind === 'undo' && choice === null) return;
      if (sid !== getSession()) return;
      const prepare = () => {
        const last = getLastSeq();
        const receipt = `history:${sid}:${kind}:${message.id}:${last}${stop ? ':stop' : ''}`;
        const body = { message_id: message.id, expected_last_seq: last, client_request_id: keys.keyId(receipt) };
        if (stop) body.stop = true;
        const fresh = { receipt, body, result: null, applied: false };
        pendingByAction.set(actionKey, fresh);
        return fresh;
      };
      let pending = pendingByAction.get(actionKey) || prepare();
      const execute = () => client[kind](sid, pending.body);
      const attempt = async () => {
        // A lost answer is retried once with the same key; the server replays its receipt.
        try { pending.result = await execute(); } catch (error) { if (error.status) throw error; pending.result = await execute(); }
      };
      if (!pending.result) {
        try { await attempt(); } catch (error) {
          // Refused because work is still running: offer to stop it, then undo.
          if (kind !== 'undo' || pending.body.stop || error.status !== 409 || !/^Resolve the existing run/.test(error.message || '')) throw error;
          keys.forgetKey(pending.receipt);
          stop = true;
          choice = await confirmUndo(!!draft.trim(), { stop, blocked: 'Something is still running in this chat.', from: input() });
          if (choice === null) { pendingByAction.delete(actionKey); return; }
          if (sid !== getSession()) return;
          pending = prepare();
          await attempt();
        }
      }
      const data = pending.result;
      if (sid !== getSession()) return;
      if (kind === 'undo') {
        if (!pending.applied && choice !== 'keep') {
          const text = typeof data.text === 'string' ? toDisplayBullets(pointedIn(data.text)?.text ?? data.text) : '';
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
