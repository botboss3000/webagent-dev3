// An agent with no open session yet (no Main Chat): the first send creates one. The typed text
// is kept as the new session's draft, the chat attaches to the session, and the draft is sent.
// Files picked with + create it the same way; they are then staged in its composer, not sent.
import { createChatClient } from '../core/client.js';
import { enterSubmits } from '../core/composer-enter.js';
import { saveDraft } from '../core/composer-draft.js';
import { signInCommand } from '../core/sign-in-panel.js';

/**
 * Arms `surface` to create a session on first send or attach; returns the disarm function.
 * `before` runs first on each send (a signed-out visitor's guest sign-in); `signIn(command)` answers
 * a typed /login or /signup, which starts no session.
 */
export function armNewSession({ surface, composer, agentId, request, attach, note, before, signIn }) {
  const client = createChatClient({ request, note, createStream: () => ({ addEventListener() {}, close() {} }) });
  let creating = false, disarmed = false;
  async function create(files = []) {
    const field = composer.querySelector('.composer-input');
    const text = field?.value.trim() || '';
    if ((!text && !files.length) || creating) return;
    creating = true;
    try {
      const command = signInCommand(text);
      if (command) {
        field.value = '';
        field.dispatchEvent(new Event('input', { bubbles: true }));
        await signIn?.(command);
        return;
      }
      await before?.();
      const summary = await request(`/agents/${encodeURIComponent(agentId)}/access-summary`);
      const privacy = summary.conversation_privacy;
      if (!privacy) throw new Error('Conversation privacy unavailable; retry before sending.');
      const item = await client.create({ agent_id: agentId, client_request_id: crypto.randomUUID(), expected_conversation_privacy: privacy });
      saveDraft(item.id, text);
      field.value = '';
      field.dispatchEvent(new Event('input', { bubbles: true }));
      await attach(item);
      // The attached session's staging (chat/session/attachments.js) now listens on the surface.
      if (files.length) surface.dispatchEvent(new CustomEvent('chat:attach-files', { detail: { files } }));
      else await surface.chatControl?.send();
    } catch (error) {
      // Another chat was opened meanwhile: its transcript is not the place for this.
      if (!disarmed) note(error.message);
    } finally { creating = false; }
  }
  const onClick = (event) => { if (event.target.closest('.composer-btn-send')) void create(); };
  const onKey = (event) => {
    const field = event.target.closest?.('.composer-input');
    if (!field || !enterSubmits(event, field.dataset.enter || 'newline', matchMedia('(pointer: coarse)').matches)) return;
    event.preventDefault();
    void create();
  };
  const onFiles = (event) => { if (event.detail?.files?.length) void create([...event.detail.files]); };
  composer.addEventListener('click', onClick);
  composer.addEventListener('keydown', onKey);
  surface.addEventListener('chat:attach-files', onFiles);
  return () => {
    disarmed = true;
    composer.removeEventListener('click', onClick);
    composer.removeEventListener('keydown', onKey);
    surface.removeEventListener('chat:attach-files', onFiles);
  };
}
