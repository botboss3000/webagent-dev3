// An agent with no open session yet (no Main Chat): the first send creates one. The typed text
// is kept as the new session's draft, the chat attaches to the session, and the draft is sent.
import { createChatClient } from '../../../ui/chat/core/client.js';
import { enterSubmits } from '../../../ui/chat/core/composer-enter.js';
import { saveDraft } from '../../../ui/chat/core/composer-draft.js';

/** Arms `surface` to create a session on first send; returns the disarm function. */
export function armNewSession({ surface, composer, agentId, request, attach, note }) {
  const client = createChatClient({ request, note, createStream: () => ({ addEventListener() {}, close() {} }) });
  let creating = false;
  async function create() {
    const field = composer.querySelector('.composer-input');
    const text = field?.value.trim() || '';
    if (!text || creating) return;
    creating = true;
    try {
      const summary = await request(`/agents/${encodeURIComponent(agentId)}/access-summary`);
      const privacy = summary.conversation_privacy;
      if (!privacy) throw new Error('Conversation privacy unavailable; retry before sending.');
      const item = await client.create({ agent_id: agentId, client_request_id: crypto.randomUUID(), expected_conversation_privacy: privacy });
      saveDraft(item.id, text);
      field.value = '';
      field.dispatchEvent(new Event('input', { bubbles: true }));
      await attach(item);
      await surface.chatControl?.send();
    } catch (error) {
      note(error.message);
    } finally { creating = false; }
  }
  const onClick = (event) => { if (event.target.closest('.composer-btn-send')) void create(); };
  const onKey = (event) => {
    const field = event.target.closest?.('.composer-input');
    if (!field || !enterSubmits(event, field.dataset.enter || 'newline', matchMedia('(pointer: coarse)').matches)) return;
    event.preventDefault();
    void create();
  };
  composer.addEventListener('click', onClick);
  composer.addEventListener('keydown', onKey);
  return () => { composer.removeEventListener('click', onClick); composer.removeEventListener('keydown', onKey); };
}
