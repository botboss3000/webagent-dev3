// The chat in the browser extension's side panel (web/browser-extension/chat.html frames this
// page). Requests use the person's own app sign-in, as the app's Chat page does.
import { mountChat } from '../chat/chat.js';
import { installSelectLists } from '../components/select-list/select-list.js';
import { installHighlightRelease } from '../components/highlight-release/highlight-release.js';
import { installHoverTips } from '../components/tooltip/tooltip.js';
import { api } from '../shell/api.js';

installHighlightRelease();
installSelectLists();
installHoverTips();

const params = new URL(location.href).searchParams;
const id = params.get('session_id');
// The browser's own light or dark setting: the app's saved choice is not readable in a frame.
const systemLight = matchMedia('(prefers-color-scheme: light)');
function applyTheme() {
  document.documentElement.style.colorScheme = systemLight.matches ? 'light' : 'dark';
  document.body.classList.toggle('light-mode', systemLight.matches);
}
applyTheme();
systemLight.addEventListener('change', applyTheme);

let row = null;
if (id) {
  // The conversation driving the browser, in its own agent's look from the first paint. One that
  // was deleted or is not this person's falls back to their most recent chat.
  const data = await api('/sessions/' + encodeURIComponent(id) + '?view=summary').catch(() => null);
  if (data) row = { ...(data.session || {}), id };
}
await mountChat(document.getElementById('chat-panel'), 'mobile', row?.agent_id, null, row);
window.lucide?.createIcons();
// Tells the extension's page the chat is showing. Only the framing extension's exact address,
// which the server checked, receives it.
if (window.parent !== window) window.parent.postMessage({ source: 'webagent-panel', type: 'ready' }, params.get('origin'));
