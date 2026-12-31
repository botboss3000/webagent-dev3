// The browser of a person signed in to the chat on a website (docs/browser-page.md, "In a website's chat"):
// starts it for them and stops it when they leave. Nothing of it is loaded for anybody else, and the website's
// page hears no address, title or picture of it.
import { setDoor } from '../pages/agent/browser/door.js';

/** Lists and cards the browser draws, which the chat alone does not need. */
const STYLES = ['card/card.css', 'list/list.css'].map((name) => new URL('../components/' + name, import.meta.url).href);

const RETRY_MS = 5000;

/**
 * `root` is the chat, `agentId` its one agent. `signIn()` gives the present { token, userId }, or null when there is
 * none that still counts; `renew()` makes a new one; `lost()` tells whether nobody can be signed in again without the
 * person. `request`, `transport` and `meta` are the chat's own, `openChat(id)` opens another chat here, `visible()`
 * tells whether the person sees the chat and `asks(chat)` hears that the agent asks them something.
 */
export function createWidgetBrowser({ root, agentId, signIn, renew, lost, request, transport, meta, openChat, visible, asks }) {
  /** Whose browser it is: { userId, link }. */
  let now = null;
  let runs = [];
  let again = 0;

  setDoor({
    website: true,
    request,
    openChat,
    // What the chat around it does with a run, a welcome or people is not for the message box of Point.
    chat: { mount: 'widget', meta, transport: { connect: false, request, createStream: transport.createStream, resolveAsset: transport.resolveAsset, onLogin: transport.onLogin, get me() { return transport.me; }, welcome: null, starterRow: true } },
    async token(used = '') {
      const whose = now;
      if (!whose) return '';
      const good = () => { const its = signIn(); return its && its.token !== used ? its : null; };
      const its = good() || (await renew(), good());
      if (now !== whose) return '';
      if (its?.userId === whose.userId) return its.token;
      if (its || lost()) end();
      return '';
    },
  });

  function end() {
    clearTimeout(again);
    const last = now;
    now = null;
    last?.link?.end();
  }

  return {
    /** Somebody signed in or was renewed: `has` tells whether they have the browser here. */
    async person(userId, has) {
      if (has && now?.userId === userId) return;
      end();
      if (!has || !userId) return;
      const mine = now = { userId, link: null };
      for (const href of STYLES) if (!document.querySelector(`link[href="${href}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
      try {
        const { linkAgentBrowser } = await import('../pages/agent/browser/agent-link.js');
        if (now !== mine) return;
        mine.link = linkAgentBrowser({ userId, agents: () => [{ id: agentId, browserControl: true }], website: { visible, asks } });
        // The chat may have opened while this was loading.
        if (!root.dataset.session) return;
        mine.link.session(root, { id: root.dataset.session, agent_id: agentId });
        mine.link.runs(root, runs);
      } catch (error) {
        console.warn('browser:', error?.message);
        if (now !== mine) return;
        now = null;
        // A dropped connection, for example: once more in a while, unless somebody else came or this one left.
        again = setTimeout(() => { void this.person(userId, has); }, RETRY_MS);
      }
    },
    /** The chat's runs, as last heard. */
    runs(items) { runs = items; },
    end,
  };
}
