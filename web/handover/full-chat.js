// The visitor's whole chat on the page behind a link (docs/outside-agents/handover.md 6.2), read
// only when the visitor asks for it: the page itself needs none of this. A person with an account
// opens the chat in the app instead.
import { mountChat } from '../chat/chat.js';
import { createFetchStream } from '../chat/core/fetch-stream.js';
import { seedChatConfig } from '../components/chat-config/chat-config.js';

const RECHECK_MS = 10_000;
const STYLES = ['components/scrollbars/scrollbars.css', 'components/confirm-dialog/confirm-dialog.css', 'components/control-box/control-box.css', 'chat/chat.css',
  'chat/header/header.css', 'chat/composer-above.css', 'chat/composer/composer.css', 'chat/controls/input/input.css'];
// In this order: the second changes what the first one made.
const SCRIPTS = ['vendor/lucide/lucide.min.js', 'components/icon/lucide-new-only.js', 'vendor/marked.min.js', 'vendor/purify.min.js', 'components/scrollbars/scrollbars.js'];

const loaded = (element) => new Promise((resolve, reject) => {
  element.addEventListener('load', resolve);
  element.addEventListener('error', () => reject(Error('A file of the chat could not be loaded')));
  document.head.append(element);
});
const address = (file) => new URL('../' + file, import.meta.url).href;

async function looks() {
  await Promise.all([
    ...STYLES.map((file) => loaded(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: address(file) }))),
    ...SCRIPTS.map((file) => loaded(Object.assign(document.createElement('script'), { src: address(file), async: false }))),
  ]);
}

/**
 * Shows the chat of `page` (the answer that opened the link) in `panel`, under `bar`, which says
 * what waits; `back` is where the visitor came from. `request` and `authorization` carry the page's credential. Returns what ends it.
 */
export async function showFullChat({ page, panel, bar, request, authorization, back, warning, ready }) {
  await looks();
  const pictures = new Map();
  let over = false, asked = 0;
  const check = async () => {
    if (over || document.hidden) return;
    const mine = ++asked;
    const answer = await request('/handover/waiting').catch(() => null);
    if (!answer || over || mine !== asked) return;
    bar.toggleAttribute('data-waiting', Boolean(answer.waiting));
    const text = answer.waiting ? `Waiting for you: ${answer.waiting.need}`
      : `Nothing is waiting for you now. You can go back to ${back}.`;
    if (bar.textContent !== text) bar.textContent = text;
  };
  const layout = matchMedia('(max-width: 800px)').matches ? 'mobile' : 'desktop';
  seedChatConfig({ agent: page.agent_id, profile: layout, docs: page.web_chat[layout] });
  ready();
  // Not the app's own chat column: it changes no address and holds no screen lock.
  panel.dataset.chatSecondary = 'yes';
  panel.secretWarning = warning;
  await mountChat(panel, layout, page.agent_id, {
    connect: false,
    // Nothing of this chat stays in the browser when the tab is closed.
    keepCopy: false,
    welcome: null,
    me: { user_id: page.user_id, is_guest: true, is_admin: false },
    request,
    createStream: (url) => createFetchStream(url, { headers: () => authorization }),
    resolveAsset: async (url) => {
      if (pictures.has(url)) return pictures.get(url);
      const response = await fetch(url, { credentials: 'omit', headers: authorization });
      if (!response.ok) throw Error('Attachment access denied');
      const picture = URL.createObjectURL(await response.blob());
      pictures.set(url, picture);
      return picture;
    },
    onRuns: () => void check(),
  }, null, page.agent || { name: 'Agent' });
  const timer = setInterval(check, RECHECK_MS);
  document.addEventListener('visibilitychange', () => void check());
  void check();
  await panel.attachChat({ id: page.session_id, agent_id: page.agent_id });
  return () => {
    over = true;
    clearInterval(timer);
    for (const url of pictures.values()) URL.revokeObjectURL(url);
  };
}
