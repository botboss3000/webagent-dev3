// Chat Designer row in Chat options (the control keeps its id, chat-configurator). The look itself is
// edited on the agent's own Chat Designer page (Agents → the agent → Chat Designer); in a real chat the
// row opens it. Shown only to someone who can manage the chat's agent.

import { icon } from '../../../components/icon/icon.js';
import { api } from '../../../shell/api.js';
import { optionRow } from '../chat-options/panel.js';

/** The Chat Designer page's address inside the app for one agent. */
export function designerUrl(agentId) {
  const url = new URL(location.href);
  url.searchParams.delete('main');
  url.hash = '#/agents/' + encodeURIComponent(agentId) + '/chat-designer';
  return url.href;
}

// Moves inside the app without a reload, as the shell's own links do.
function go(href) {
  const oldURL = location.href;
  history.pushState(null, '', href);
  window.dispatchEvent(new HashChangeEvent('hashchange', { oldURL, newURL: location.href }));
}

/** The Chat Designer row of a real chat; `open` opens the Chat Designer page. */
export function configuratorRow(open) {
  return optionRow({
    glyph: icon('layers', 18),
    label: 'Chat Designer',
    chevron: true,
    onClick: open,
  });
}

/** The Chat options rows; none for someone who cannot manage the open chat's agent. */
export async function panelItem(context) {
  const mount = context.surface?.closest('[data-chat-mount]') || document.querySelector('[data-chat-mount]');
  const agentId = mount?.dataset.chatAgent || 'shared_default';
  // The overlay answers only someone who can manage the agent (404 otherwise).
  const doc = await api(`/agents/${encodeURIComponent(agentId)}/chat-config/web`).catch(() => null);
  if (!doc) return null;
  return configuratorRow(() => { context.close(); go(designerUrl(agentId)); });
}
