// Starts a chat with an agent and sends its first message, for pages that hand a job to an
// agent (Ability configuration's failed-Save diagnosis, the chat configurator's Save to JSON).
// `request(path, method, body)` is the page's /api/v3 helper. Resolves to the new session id
// and its address; the caller decides whether to open it.

/** Creates a session with `agent` and sends `text` as its first message. */
export async function startAgentChat(request, text, { agent = 'shared_default' } = {}) {
  const session = await request('/sessions', 'POST', { agent_id: agent, client_request_id: crypto.randomUUID() });
  const id = session.id || session.session_id || session.session?.id;
  if (!id) throw new Error('The chat was not created');
  await request('/sessions/' + encodeURIComponent(id) + '/messages', 'POST',
    { text, attachment_ids: [], client_message_id: crypto.randomUUID() });
  return { id, url: '/app?session_id=' + encodeURIComponent(id) };
}
