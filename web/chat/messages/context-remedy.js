// A run that stopped because the context filled up can carry a fix an agent operator may approve:
// raise this agent's compaction trigger. Operators approve or deny it on the card; anyone else is
// told an operator was notified. Returns null for a notice without that fix.
import { createChatAction } from '../../../ui/chat/core/chat-action-panel.js';

const count = (value) => Number(value || 0).toLocaleString('en-US');

/** `context` is { client, getSession, getAccess, note } from the surface the transcript sits in. */
export function contextRemedyCard(title, notice, item, { client, getSession, getAccess, note }) {
  const fix = notice.remedy;
  if (fix?.kind !== 'raise_compaction_trigger' || !Number.isSafeInteger(fix.to_tokens)) return null;
  const to = count(fix.to_tokens);
  const outcome = {
    approved: `Approved: this agent's compaction trigger is now ${to} tokens. To continue, write a new message in the chat.`,
    denied: 'Declined. To continue, write a new message in the chat.',
  };
  if (outcome[fix.state]) return createChatAction({ title, message: outcome[fix.state] });
  const contact = typeof notice.contact === 'string' && notice.contact ? ` Administrator contact: ${notice.contact}.` : '';
  if (getAccess()?.agent_operator !== true) {
    return createChatAction({
      title,
      message: (fix.operator_notified
        ? `An agent operator has been notified and can raise this agent's compaction trigger to ${to} tokens. After that, write a new message to continue.`
        : `Ask an agent operator to raise this agent's compaction trigger to ${to} tokens, then write a new message to continue.`) + contact,
    });
  }
  let card;
  const decide = (decision) => async () => {
    card.querySelectorAll('button').forEach((button) => { button.disabled = true; });
    try { await client.contextRemedy(getSession(), item.run_id, { decision }); } catch (error) {
      card.querySelectorAll('button').forEach((button) => { button.disabled = false; });
      note(error.message);
      return;
    }
    const done = createChatAction({ title, message: outcome[decision === 'approve' ? 'approved' : 'denied'] });
    card.replaceWith(done);
    card = done;
    // The requester's own run resumes with the new trigger; otherwise a new message continues.
    if (decision !== 'approve') return;
    try {
      await client.resume(item.run_id, { client_request_id: `context-remedy:${item.run_id}` });
      done.querySelector('.chat-action-message').textContent = `Approved: this agent's compaction trigger is now ${to} tokens. Resuming the run.`;
    } catch { /* The approval stands; a new message continues. */ }
  };
  card = createChatAction({
    title,
    message: `Fix: raise this agent's compaction trigger from ${count(fix.from_tokens)} to ${to} tokens.`,
    actions: [{ label: 'Deny', kind: 'deny', run: decide('deny') }, { label: 'Approve', kind: 'approve', run: decide('approve') }],
  });
  return card;
}
