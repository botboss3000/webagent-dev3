// What a notification about an agent wears: the look of that agent's own chat, by the rules of the
// pop-ups its chat opens (components/appearance/chat-look.js). Each agent's look is read once and
// kept on a hidden element, from which every card copies it.
import { loadChatConfig } from '../../components/chat-config/chat-config.js';
import { applyChatLook } from '../../components/appearance/chat-look.js';
import { copyLook } from '../../components/appearance/panel-look.js';

const looks = new Map();
let shelf = null;
let painted = '';

function sourceOf(agent) {
  if (!looks.has(agent)) {
    const source = document.createElement('div');
    shelf.append(source);
    looks.set(agent, { source, ready: loadChatConfig('chat-shell.json', { agent, profile: 'desktop' })
      .then((config) => { source.look = config; applyChatLook(source, config.appearance, config.surface); }) });
  }
  return looks.get(agent);
}

// The look is painted for one theme: after a switch between light and dark it is painted again, and
// the cards that wear it follow (applyChatLook).
function follow() {
  const mode = document.body.classList.contains('light-mode') ? 'light' : 'dark';
  if (mode === painted) return;
  painted = mode;
  for (const { source } of looks.values()) if (source.look) applyChatLook(source, source.look.appearance, source.look.surface);
}

/** Dresses `node` as `agent`; resolves once it is. Without a readable look it keeps the app's own. */
export async function wearAgent(node, agent) {
  if (!shelf) {
    shelf = document.createElement('div');
    shelf.hidden = true;
    document.body.append(shelf);
    painted = document.body.classList.contains('light-mode') ? 'light' : 'dark';
    new MutationObserver(follow).observe(document.body, { attributeFilter: ['class'] });
  }
  node.dataset.panel = 'popup';
  const look = sourceOf(agent);
  await look.ready.catch(() => {});
  copyLook(look.source, node);
}

/** Somebody may have changed a look: the next card of each agent reads it again. */
export function forgetLooks() {
  looks.clear();
}
