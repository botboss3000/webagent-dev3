// Mounts the chat shell partial into a host element, then its own header, transcript and composer.
// Behaviour only: the markup is chat.html, the frame styles are chat.css.

import { WEB_ASSET_VERSION } from '../shell/version.js';
import { mountChatHeader } from './header/header.js';
import { mountComposer } from './composer/composer.js';
import { mountMessages } from './messages/messages.js';
import { connectMainChat } from './session/session.js';

const PARTIAL = new URL(`./chat.html?v=${WEB_ASSET_VERSION}`, import.meta.url);
const SHELL_CONFIG = '/config/web/chat/chat-shell.json';

let shellConfig;

async function loadShellConfig() {
  if (shellConfig !== undefined) return shellConfig;
  shellConfig = null;
  try {
    const response = await fetch(SHELL_CONFIG, { headers: { accept: 'application/json' } });
    if (response.ok) shellConfig = await response.json();
  } catch {
    // Without the config each mount keeps the profile it declared.
  }
  return shellConfig;
}

// The mount declares its profile; narrow_follows_mobile decides whether a narrow window hands over.
async function resolveProfile(mount) {
  if (mount === 'mobile') return mount;
  const narrow = window.matchMedia('(max-width: 800px)').matches;
  if (!narrow) return mount;
  const config = await loadShellConfig();
  return config?.[mount]?.narrow_follows_mobile === true ? 'mobile' : mount;
}

export async function mountChat(host, mount = 'desktop', agent = '') {
  if (!host) return host;
  const profile = await resolveProfile(mount);
  // A host keeps the identity it was filled for, so a different agent or profile replaces it.
  const identity = `${profile}|${agent}`;
  if (host.dataset.chatMount === identity) return host;
  const response = await fetch(PARTIAL, { headers: { accept: 'text/html' } });
  if (!response.ok) throw new Error(`chat shell ${response.status}`);
  host.disconnectChat?.();
  host.replaceChildren();
  host.innerHTML = await response.text();
  host.dataset.mounted = 'yes';
  host.dataset.profile = profile;
  host.dataset.chatMount = identity;
  host.dataset.chatAgent = agent;
  await mountChatHeader(host.querySelector('.chat-panel-head'));
  await mountMessages(host.querySelector('#chat-messages'), host.dataset.profile);
  await mountComposer(host.querySelector('#composer'));
  // The surface draws first; the session attaches when it answers. Until the session panel
  // chooses one, every chat shows the default agent's Main Chat.
  void connectMainChat(host, agent || 'shared_default')
    .then((disconnect) => { host.disconnectChat = disconnect; })
    .catch((error) => console.warn('chat: session unavailable', error));
  return host;
}
