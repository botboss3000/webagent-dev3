// Chat options: the composer button that opens a panel of other controls' rows (attach, mode,
// models, context-summary, ...), each supplied by that control's panelItem(context).
// chat-footer.json sets it: controls.chat-options.icon is "avatar" (the open chat's agent, a
// coloured circle with its initial) or any icon name such as "plus"; controls.chat-options.context_ring
// (default true) draws the session's context usage around either face; controls.chat-options.items lists the
// rows in order; controls.chat-options.phone_surface is "shelf" (default: in a mobile mount the
// panel is a sheet rising from the chat's lower edge) or "popover" (the desktop's popover there
// too). The avatar is ringed by the session's context usage (controls/context-summary).
// On a phone the sheet also opens by a swipe up from the screen's lower edge, as the session
// shelf opens from the right edge (components/drawer-swipe).

import { agentAvatarElement } from '../../../components/agent-avatar/agent-avatar.js';
import { icon } from '../../../components/icon/icon.js';
import { contextRing, paintContextRing } from '../context-summary/context-summary.js';
import { loadControl } from '../registry.js';
import { addDrawer } from '../../../components/drawer-swipe/drawer-swipe.js';
import { inMobileMount, openOptionsPanel } from './panel.js';

const AVATAR_SIZE = 24;
const DEFAULT_ITEMS = ['attach', 'mode', 'browser', 'models', 'details', 'context-summary', 'chat-configurator'];

/* One configured row, or nothing when the id is unknown or the control has no row to show. */
async function itemFor(id, context) {
  const module = await loadControl(id);
  if (!module?.panelItem) return null;
  try {
    return await module.panelItem(context);
  } catch {
    return null;
  }
}

/* The button's face: the agent's avatar or the configured icon, inside the context ring unless
   the config turns the ring off. */
function faceFor(glyph, agent, ring) {
  const face = document.createElement('span');
  face.className = 'chat-options-face';
  const avatar = document.createElement('span');
  avatar.className = 'chat-options-avatar';
  if (glyph === 'avatar' && agent?.name) avatar.append(agentAvatarElement(agent, AVATAR_SIZE));
  else avatar.append(icon(glyph === 'avatar' ? 'plus' : glyph, 18));
  face.append(avatar);
  if (ring) face.append(contextRing());
  return face;
}

export function create(settings = {}) {
  const glyph = typeof settings.icon === 'string' && settings.icon ? settings.icon : 'avatar';
  const ring = settings.context_ring !== false;
  const items = Array.isArray(settings.items) ? settings.items.filter((id) => typeof id === 'string') : DEFAULT_ITEMS;
  const phoneSurface = settings.phone_surface === 'popover' ? 'popover' : 'shelf';
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'composer-btn composer-btn-chat-options';
  button.setAttribute('aria-label', 'Chat options');
  button.setAttribute('aria-haspopup', 'dialog');
  button.setAttribute('aria-expanded', 'false');
  button.title = 'Chat options';
  // The avatar shows once the chat knows its agent (chat.js calls showAgent); until then the
  // plus sits inside the context ring.
  button.append(faceFor(glyph, null, ring));
  button.showAgent = (agent) => {
    if (glyph === 'avatar') button.replaceChildren(faceFor(glyph, agent?.name ? agent : null, ring));
    if (ring) paintContextRing(button);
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
        phoneSurface,
      });
    } catch (error) {
      button.dispatchEvent(new CustomEvent('chat:note', { bubbles: true, detail: { message: error.message } }));
    } finally {
      opening = false;
    }
  });
  // A swipe up from the lower edge opens the sheet, while the button shows and no keyboard,
  // dialog or other panel is up. The registration drops itself once the button leaves the page.
  if (phoneSurface === 'shelf') {
    let placed = false;
    const removeEdge = addDrawer({
      side: 'bottom',
      open: () => { if (!panel && !opening) button.click(); },
      enabled: () => {
        if (!button.isConnected) { if (placed) removeEdge(); return false; }
        placed = true;
        if (!inMobileMount(button) || !button.offsetParent || panel || opening) return false;
        if (document.body.classList.contains('kb-open')) return false;
        const focused = document.activeElement;
        if (focused?.matches?.('input, textarea, select, [contenteditable="true"]')) return false;
        return !document.querySelector('[aria-modal="true"], dialog[open]');
      },
    });
  }
  // A button mounted after the chat learned its agent (a config reload) picks the avatar up.
  setTimeout(() => button.showAgent(button.closest('[data-chat-mount]')?.chatAgentMeta), 0);
  return button;
}
