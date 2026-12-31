// How the browser's files reach the app's server: in the app with the sign-in cookie, in the chat on a website
// (web/embed/browser.js) with that chat's own sign-in, for its one agent (docs/browser-page.md).
import { api, csrf } from '../../../shell/api.js';

// Kept on the window: the shell and the page may each load a copy of this file (one with ?v=).
const KEY = '__agentBrowserDoor';

const app = {
  website: false,
  request: api,
  /** The CSRF token; with `used`, one that was refused, it is read again and the shell hears of a new one (shell/api.js). */
  async token(used = '') {
    if (!used) return csrf();
    const me = await fetch('/api/v3/auth/me', { cache: 'no-store' }).then((got) => got.json()).catch(() => ({}));
    if (me.csrf_token && me.csrf_token !== await csrf()) window.dispatchEvent(new CustomEvent('v3-csrf-changed', { detail: { token: me.csrf_token } }));
    return me.csrf_token || '';
  },
  async openChat(id) { await (await import('../../../shell/open-chat.js')).openInChat(id); },
};

/**
 * What a website's chat puts in the app's place: `website: true`, `request(path, method, body)`,
 * `token(used)` (its sign-in, '' when the person has none any more), `openChat(id)`, and `chat`, how a
 * message box of that chat is mounted: { mount, transport, meta }.
 */
export const setDoor = (its) => { globalThis[KEY] = its; };
export const door = () => globalThis[KEY] ?? app;

/** One JSON request of the browser with `agent`, sent once more when the sign-in was renewed meanwhile. */
export async function ask(path, { agent, body, signal }) {
  const { website, token } = door();
  const send = (used) => {
    signal?.throwIfAborted(); // the person may have signed out while the sign-in was read
    if (website && !used) return new Response('{}', { status: 401 });
    return fetch('/api/v3/browser/page/' + path, {
      method: 'POST', credentials: website ? 'omit' : 'same-origin', cache: 'no-store', signal, body: JSON.stringify(body),
      headers: { 'content-type': 'application/json', 'x-browser-agent': agent, ...(website ? { authorization: 'Bearer ' + used } : { 'x-csrf-token': used }) },
    });
  };
  const used = await token();
  const answer = await send(used);
  if (answer.status !== (website ? 401 : 403) || !used) return answer;
  const next = await token(used);
  return next && next !== used ? send(next) : answer;
}
