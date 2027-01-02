// The browser of a person in the chat on a website (docs/browser-page.md, "In a website's chat"), also of a visitor
// where the agent's owner gives it to visitors (docs/browser-visitors.md): starts it for them and stops it when
// they leave. Nothing of it is loaded for anybody else, and the website's
// page hears no address, title or picture of it.
import { setDoor } from '../pages/agent/browser/door.js';

/** Lists and cards the browser draws, which the chat alone does not need. */
const STYLES = ['card/card.css', 'list/list.css'].map((name) => new URL('../components/' + name, import.meta.url).href);

const RETRY_MS = 5000;

/** Nobody has the browser here now: what it kept for a visitor goes. Loads a file only when there is something. */
function forgetVisitor() {
  let kept = null;
  try { kept = localStorage.getItem('agent-browser-visitor'); } catch { /* nothing is kept here */ }
  return kept ? import('../pages/agent/browser/visitor.js').then(({ nowHere }) => nowHere('')).catch((error) => console.warn('browser:', error?.message)) : null;
}

/**
 * `root` is the chat, `agentId` its one agent. `signIn()` gives the present { token, userId }, or null when there is
 * none that still counts; `renew()` makes a new one; `lost()` tells whether nobody can be signed in again without the
 * person. `request`, `transport` and `meta` are the chat's own, `openChat(id)` opens another chat here, `visible()`
 * tells whether the person sees the chat and `asks(chat)` hears that the agent asks them something.
 */
export function createWidgetBrowser({ root, agentId, signIn, renew, lost, request, transport, meta, openChat, visible, asks }) {
  /** Whose browser it is: { userId, guest, link }. */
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
      if (its || lost()) { end(); if (!its) forgetVisitor(); }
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
    /** Somebody signed in or was renewed: `has` tells whether they have the browser here, `guest` that they are a visitor. */
    async person(userId, has, guest) {
      // The same account can have become a person's own: their browser starts afresh.
      if (has && now?.userId === userId && now.guest === guest) return;
      end();
      if (!has || !userId) { void forgetVisitor(); return; }
      const mine = now = { userId, guest, link: null };
      for (const href of STYLES) if (!document.querySelector(`link[href="${href}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href }));
      try {
        const [{ linkAgentBrowser }, { keptAs }] = await Promise.all([import('../pages/agent/browser/agent-link.js'), import('../pages/agent/browser/visitor.js')]);
        if (now !== mine) return;
        mine.link = linkAgentBrowser({ userId: keptAs(userId, guest), agents: () => [{ id: agentId, browserControl: true }], website: { visible, asks } });
        // The chat may have opened while this was loading.
        if (!root.dataset.session) return;
        mine.link.session(root, { id: root.dataset.session, agent_id: agentId });
        mine.link.runs(root, runs);
      } catch (error) {
        console.warn('browser:', error?.message);
        if (now !== mine) return;
        now = null;
        // A dropped connection, for example: once more in a while, unless somebody else came or this one left.
        again = setTimeout(() => { void this.person(userId, has, guest); }, RETRY_MS);
      }
    },
    /** The chat's runs, as last heard. */
    runs(items) { runs = items; },
    end,
    /** Nobody is here, and the last visitor cannot come back. */
    nobody() { end(); forgetVisitor(); },
    /** Nothing stays here of the last visitor, nor of `userId`, who signed out on the website. */
    async forget(userId) {
      end();
      await forgetVisitor();
      if (!userId) return;
      const { forgetAll } = await import('../pages/agent/browser/store.js');
      await forgetAll(JSON.stringify([userId]).slice(0, -1) + ',');
    },
  };
}
