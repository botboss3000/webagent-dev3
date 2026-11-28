// Lines the server asks the chat to show above the composer: its tools notice (the agent has no
// saved capability levels) and how many messages the viewer has left under the agent's limits.
// They sit in the progress band; each is hidden while empty.
export function mountServerNotices({ band, request, getAgentId }) {
  const make = (id) => {
    const node = Object.assign(document.createElement('p'), { id, className: 'chat-band-hint' });
    node.setAttribute('role', 'status');
    node.hidden = true;
    return node;
  };
  const tools = make('chat-privacy-notice');
  const allowance = make('chat-allowance-hint');
  band.prepend(tools, allowance);
  let gone = false;
  const show = (node, text) => { node.textContent = text; node.hidden = !text; };
  return {
    /** Takes a session snapshot's notices. Conversation privacy is not shown: an open session already has it. */
    update(data) { show(tools, typeof data?.tools_notice === 'string' ? data.tools_notice : ''); },
    /** Reads the remaining messages under the viewer's level limits; hidden when unlimited or unreadable. */
    async refresh() {
      const agent = getAgentId();
      if (!agent) return;
      try {
        const { limits } = await request(`/agents/${encodeURIComponent(agent)}/allowance`);
        if (gone) return;
        show(allowance, (limits || []).map((item) => `${Math.max(0, item.limit - item.used)} of ${item.limit} message${item.limit === 1 ? '' : 's'} left (rolling ${item.window})`).join(' · '));
      } catch { if (!gone) show(allowance, ''); }
    },
    destroy() { gone = true; tools.remove(); allowance.remove(); },
  };
}
