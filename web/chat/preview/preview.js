// The sample chat the Chat Designer page shows: the real chat mounted on the fixed sample
// conversation (sample.js) with the designer's draft look. A fake transport answers every request
// from the sample, so nothing reaches a session and every button works with nothing behind it.

import { seedChatConfig } from '../../components/chat-config/chat-config.js';
import { PREVIEW_SESSION, PREVIEW_USER, sampleSnapshot } from './sample.js';

// The agent key the draft documents are seeded under, so the real agent's held files stay as saved.
const previewAgent = (agentId) => 'preview~' + agentId;

function transport(agentId, meta) {
  const me = { user_id: PREVIEW_USER, user: 'preview', is_admin: false };
  return {
    me,
    async request(path, method = 'GET') {
      const url = String(path);
      if (url.startsWith('/sessions/' + PREVIEW_SESSION) && method === 'GET') {
        if (url.includes('/runs/') && url.includes('/logs')) return { events: [], cursor: 0, has_more: false };
        if (url.includes('/administrator/notices')) return { notices: [] };
        if (url.includes('/tree')) return { sessions: [] };
        if (url.includes('?') || url === '/sessions/' + PREVIEW_SESSION) return sampleSnapshot(previewAgent(agentId));
        return {};
      }
      // Nothing is ever sent: a send shows the chat's own "Message not sent" panel.
      if (method === 'POST' && /\/messages$/.test(url)) throw Object.assign(new Error('This is the message-not-sent panel: the sample chat sends nothing.'), { status: 503 });
      if (url === '/models/agents') return { agents: [{ id: previewAgent(agentId), name: meta?.name || 'Agent', description: meta?.description || '', avatar_color: meta?.avatar_color || '', avatar_image: meta?.avatar_image || '' }] };
      if (url.includes('/allowance')) return { limits: [] };
      return {};
    },
    createStream: () => ({ onmessage: null, onerror: null, onopen: null, addEventListener() {}, close() {} }),
    // The sample's attachment has no file behind it.
    resolveAsset: () => '',
  };
}

/** Mounts the real chat in `host` on the sample conversation, painted from `docs(profile)` (the
 *  draft's resolved chat files). */
export async function mountSample(host, mount, { agentId, meta = null, docs }) {
  const { mountChat } = await import('../chat.js');
  const agent = previewAgent(agentId);
  for (const profile of ['desktop', 'mobile', 'widget']) seedChatConfig({ agent, profile, docs: docs(profile) });
  host.dataset.chatPreview = '1';
  host.dataset.chatMount = '';
  await mountChat(host, mount, agent, transport(agentId, meta),
    { id: PREVIEW_SESSION, agent_id: agent, title: 'Preview' }, meta);
  // The buttons a chat shows only once it is shared are part of the look, so the sample shows them.
  for (const button of host.querySelectorAll('.chat-panel-head [data-chat-control]')) button.showSharing?.({ share: true, people: true, unread: 0 });
}
