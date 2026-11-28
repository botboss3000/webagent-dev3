// Connects a mounted chat surface to a session (the agent's Main Chat unless one is chosen): the transcript shows the
// session's messages and follows its live stream, the composer sends to it and Stop cancels
// its running turn. The transport is the existing chat client (ui/chat/core/client.js), the one
// part of the old chat used as is until the chat engine moves to web/ (see web/README.md).

import { api } from '../../shell/api.js';
import { createChatClient } from '../../../ui/chat/core/client.js';
import { mountProgress } from './progress.js';
import { mountPanels } from '../panels/panels.js';
import { mountAttachments } from './attachments.js';
import { mountDictation } from './dictation.js';
import { mountSharedChat } from '../sharing/sharing.js';
import { mountScreenAwake } from '../../../ui/chat/screen-awake/screen-awake.js';

// Markdown for agent replies; the libraries stay in ui/vendor/ until ui/ is retired.
const LIBRARIES = ['/ui/vendor/marked.min.js', '/ui/vendor/purify.min.js'];
// Run states that a Stop press can still cancel.
const ACTIVE = new Set(['queued', 'running', 'waiting_approval', 'waiting_gate', 'waiting_external', 'finalizing']);

function loadScript(src) {
  if (document.querySelector(`script[src="${src}"]`)) return Promise.resolve();
  return new Promise((resolve) => {
    const script = document.createElement('script');
    script.src = src;
    script.onload = script.onerror = () => resolve();
    document.head.append(script);
  });
}

/** Finds the agent's Main Chat among the caller's active sessions. */
async function findMainChat(agentId) {
  const listing = await api('/sessions?status=active');
  const sessions = Array.isArray(listing) ? listing : listing.sessions || [];
  return sessions.find((item) => item.main_chat === true && item.agent_id === agentId) || null;
}

/**
 * Attaches `surface` (a mounted chat: .chat-messages with showTranscript/addMessage, and
 * #composer) to `chosen`, a session row, or else the agent's Main Chat. Signed-out visitors and
 * agents without a Main Chat keep the sample transcript. Announces the attached row as a
 * chat:session event on the surface and returns a disconnect function.
 */
export async function connectSession(surface, agentId = 'shared_default', chosen = null) {
  const transcript = surface.querySelector('#chat-messages');
  const composer = surface.querySelector('#composer');
  if (!transcript?.showTranscript || !composer) return () => {};
  let me;
  try { me = await api('/auth/me'); } catch { return () => {}; }
  await Promise.all(LIBRARIES.map(loadScript));
  const session = chosen || await findMainChat(agentId);
  if (!session) return () => {};

  const client = createChatClient({
    request: api,
    note: (message) => console.warn('chat:', message),
    cacheUser: () => me.user_id || me.user || '',
  });
  let runs = new Map();
  // Keeps a phone's screen on (dimmed) while a run works, as the old chat did; default policy.
  const awake = mountScreenAwake(surface);
  awake.select(session.id);
  let panels = null;
  const progress = mountProgress(surface, session.id, me, client, (data) => {
    awake.runs(data.runs || []);
    panels?.runs(data.runs || []);
    panels?.components(data.components);
  });
  panels = mountPanels({
    surface, band: progress.band, list: transcript.querySelector('#chat-messages-inner') || transcript,
    sessionId: session.id, client, refresh: () => progress.poll(),
  });
  // Share, Request help and Agent active for the open session; their status line and invitation
  // dialog use the band and the surface.
  const sheet = new URL('../sharing/sharing.css', import.meta.url).href;
  if (!document.querySelector(`link[href="${sheet}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: sheet }));
  const sharing = mountSharedChat({
    root: surface.querySelector('.chat-surface') || surface, statusHost: progress.band, client,
    guard: (fn) => async (...args) => { try { return await fn(...args); } catch (error) { console.warn('chat:', error.message); } },
    note: (message) => console.warn('chat:', message), ensureSession: async () => {},
  });
  const shareSlot = document.createElement('span');
  shareSlot.className = 'chat-share-controls';
  shareSlot.append(...Object.values(sharing.controls));
  // The shelf shows them for the open session (a phone header has no room beside the title).
  surface.shareControls = shareSlot;
  void sharing.open(session.id).catch(() => {});
  const dictation = mountDictation({ composer, sessionId: session.id, client, note: (message) => progress.note(message) });
  const attachments = mountAttachments({ surface, band: progress.band, sessionId: session.id, client });
  const seen = (data) => {
    runs = new Map((data.runs || []).map((run) => [run.id, run.status]));
    progress.runs(data.runs || []);
    awake.runs(data.runs || []);
    panels.runs(data.runs || []);
    panels.components(data.components);
  };
  // Set first: the transcript's attachment links name the session.
  surface.dataset.session = session.id;
  await client.open(
    session.id,
    (data) => {
      transcript.showTranscript(data.messages || []);
      seen(data);
    },
    (item) => { transcript.addMessage(item); progress.paint(); return true; },
    () => {},
    seen,
  );
  surface.dataset.session = session.id;
  surface.dispatchEvent(new CustomEvent('chat:session', { detail: { session } }));

  async function send() {
    const field = composer.querySelector('.composer-input');
    const text = field?.value.trim() || '';
    if (!text && !attachments.count()) return;
    let ids;
    try { ids = attachments.ids(); } catch (error) { progress.note(error.message); return; }
    field.value = '';
    field.dispatchEvent(new Event('input', { bubbles: true }));
    progress.note('Sending…');
    try {
      await client.send(session.id, { text, attachment_ids: ids, client_message_id: crypto.randomUUID() });
      attachments.committed(ids);
    } catch (error) {
      // Nothing was sent: the text goes back so it is not lost.
      progress.note('');
      field.value = text;
      field.dispatchEvent(new Event('input', { bubbles: true }));
      console.warn('chat: send failed', error);
    }
  }

  async function stop() {
    const snapshot = await client.snapshot(session.id).catch(() => null);
    if (snapshot) runs = new Map((snapshot.runs || []).map((run) => [run.id, run.status]));
    for (const [id, status] of runs) {
      if (ACTIVE.has(status)) await client.cancel(id, { client_request_id: crypto.randomUUID() }).catch(() => {});
    }
  }

  // The composer redraws its buttons when it changes shape, so its events are delegated.
  const onClick = (event) => {
    if (event.target.closest('.composer-btn-send')) void send();
    else if (event.target.closest('.composer-btn-stop')) void stop();
  };
  const onKey = (event) => {
    if (event.key !== 'Enter' || event.shiftKey || event.isComposing) return;
    if (!event.target.closest?.('.composer-input')) return;
    // Phones keep Enter as a new line; the send button sends there.
    if (window.matchMedia('(pointer: coarse)').matches) return;
    event.preventDefault();
    void send();
  };
  composer.addEventListener('click', onClick);
  composer.addEventListener('keydown', onKey);
  return () => {
    composer.removeEventListener('click', onClick);
    composer.removeEventListener('keydown', onKey);
    dictation.destroy();
    attachments.destroy();
    sharing.destroy();
    shareSlot.remove();
    if (surface.shareControls === shareSlot) surface.shareControls = null;
    awake.destroy();
    panels.destroy();
    progress.destroy();
    client.disconnect();
  };
}
