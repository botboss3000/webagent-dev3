// Chat options: the composer button that opens a panel of other controls' rows (attach, mode,
// models, ...), each supplied by that control's panelItem(context). chat-footer.json sets it:
// controls.chat-options.icon is "avatar" (the open chat's agent, a coloured circle with its
// initial) or any icon name; controls.chat-options.items lists the rows in order.

import { agentAvatarElement } from '../../../components/agent-avatar/agent-avatar.js';
import { icon } from '../../../components/icon/icon.js';
import { openOptionsPanel } from './panel.js';

const ITEMS = {
  attach: () => import('../attach/attach.js'),
  mode: () => import('../mode/mode.js'),
  models: () => import('../models/models.js'),
};
const DEFAULT_ITEMS = ['attach', 'mode', 'models'];

/* One configured row, or nothing when the id is unknown or the control has no row to show. */
async function itemFor(id, context) {
  const load = ITEMS[id];
  if (!load) return null;
  try {
    const module = await load();
    return module.panelItem ? await module.panelItem(context) : null;
  } catch {
    return null;
  }
}

export function create(settings = {}) {
  const glyph = typeof settings.icon === 'string' && settings.icon ? settings.icon : 'avatar';
  const items = Array.isArray(settings.items) ? settings.items.filter((id) => typeof id === 'string') : DEFAULT_ITEMS;
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'composer-btn composer-btn-chat-options';
  button.setAttribute('aria-label', 'Chat options');
  button.setAttribute('aria-haspopup', 'dialog');
  button.setAttribute('aria-expanded', 'false');
  button.title = 'Chat options';
  // The avatar shows once the chat knows its agent (chat.js calls showAgent); until then, and
  // for an agent it cannot read, the button keeps the plus.
  button.innerHTML = icon(glyph === 'avatar' ? 'plus' : glyph, 18);
  button.showAgent = (agent) => {
    if (glyph !== 'avatar' || !agent?.name) return;
    button.replaceChildren(agentAvatarElement(agent, 24));
  };
  let panel = null;
  let opening = false;
  button.addEventListener('click', async () => {
    if (panel) return panel.close();
    if (opening) return;
    opening = true;
    try {
      panel = await openOptionsPanel({
        anchor: button,
        label: 'Chat options',
        build: async (context) => (await Promise.all(items.map((id) => itemFor(id, context)))).flat(),
        onClose: () => { panel = null; },
      });
    } catch (error) {
      button.dispatchEvent(new CustomEvent('chat:note', { bubbles: true, detail: { message: error.message } }));
    } finally {
      opening = false;
    }
  });
  // A button mounted after the chat learned its agent (a config reload) picks the avatar up.
  setTimeout(() => button.showAgent(button.closest('[data-chat-mount]')?.chatAgentMeta), 0);
  return button;
}
