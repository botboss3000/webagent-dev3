// The browser of a chat inside that chat (docs/browser-page.md, "In the chat"): one card in the transcript, at the
// run that used the browser last. It shows a small picture, the website and what the agent does; a press opens the
// browser over the conversation (stage.js). Needs nothing of the app around the chat.
import { requestTouchVibration } from '../../components/vibrate/vibrate.js';
import { readLink } from '../../pages/agent/browser/page-link.js';
import { door } from '../../pages/agent/browser/door.js';
import { createSignInCard } from '../../pages/agent/browser/sign-in-card.js';
import { overlayLook } from '../../pages/agent/browser/look.js';
import { controlText } from '../../pages/agent/browser/overlay.js';
import { addStyles, pictureBox } from './pictures.js';
import { cardPlace, cardTab, liveRun, runOfTab, siteOf, tabsOfChat } from './place.js';
import { openStage } from './stage.js';

const MOVED = 'The app was closed, so the agent goes on in the server\'s browser.';
const ELSEWHERE = 'Not open here. It may be open in another window or on another device.';

/**
 * Mounts it on the chat `surface`, which has the session `chat` of the person `userId` with the agent open. `toPage`,
 * when there is one, leads to the Browser page. Returns { runs(items), destroy() } and puts { tabs(), open(tab), follow(link) } on
 * `surface.chatBrowser` for the Chat options row and for links where there is no Browser page.
 */
export function mountChatBrowser({ surface, agentId, userId, chat, toPage }) {
  const list = surface.querySelector('#chat-messages-inner');
  if (!list) return { runs() {}, destroy() {} };
  let ended = false;
  let runs = [];
  let tabs = [];
  let doing = '';
  let stage = null;
  let drawn = '';
  /** The run that went on in the server browser because the app was closed. */
  let moved = '';
  let shown = null;
  /** When the person last sent a message here: that hands a tab back, also one of a browser that does not run now. */
  let sent = 0;
  const card = Object.assign(document.createElement('div'), { className: 'chat-browser-card' });
  const show = Object.assign(document.createElement('button'), { type: 'button', className: 'card card-action chat-browser-show' });
  const control = Object.assign(document.createElement('div'), { className: 'chat-browser-control', hidden: true });
  const says = Object.assign(document.createElement('span'), { className: 'chat-browser-says' });
  const back = Object.assign(document.createElement('button'), { type: 'button', className: 'btn btn-sm', textContent: 'Hand back' });
  control.append(says, back);
  /** A sign-in in a tab of this chat that could be saved; never on a website. */
  const signIn = createSignInCard(async (id, yes) => (await import('../../pages/agent/browser/page.js')).answerSignIn(agentId, userId, id, yes));
  card.append(show, control, signIn.element);
  show.dataset.press = 'wide';
  back.addEventListener('click', async (event) => {
    requestTouchVibration(event);
    back.disabled = true;
    try {
      if (isMoved()) { await surface.chatClient.browser(chat, { browser: 'page' }); moved = ''; paint(); } else await (await import('../../pages/agent/browser/page.js')).handBack(agentId, userId, held().id);
    } catch (error) { says.textContent = error.message; }
    back.disabled = false;
  });
  show.addEventListener('click', (event) => {
    requestTouchVibration(event);
    open(shown?.link ? { link: shown.link } : { tab: shown?.tab });
  });
  addStyles();

  function open(what) {
    if (stage) { if (what.tab || what.link) stage.show(what); return; }
    stage = openStage({ surface, agentId, userId, ...what, toPage, onClose: () => { stage = null; } });
  }

  /** Where the agent gave a link to a page of this chat, when this window has none of its tabs. */
  function elsewhere() {
    for (const link of [...list.querySelectorAll('.bubble-row a[href*="pageChat="]')].reverse()) {
      const its = readLink(link.href);
      const run = link.closest('.bubble-row').dataset.runId;
      if (its?.url && its.agentId === agentId && its.chat === chat && run) return { site: siteOf(its.url), text: ELSEWHERE, run, link: its };
    }
    return null;
  }

  function what() {
    const tab = cardTab(tabs, chat);
    if (isMoved()) return { site: MOVED, run: moved };
    if (doing) {
      const run = liveRun(runs) || (tab && runOfTab(tab, runs));
      return run ? { site: siteOf(tab?.url) || 'Browser', text: doing, picture: tab?.picture, run, tab: tab?.id, busy: true } : null;
    }
    if (!tab) return elsewhere();
    const run = runOfTab(tab, runs);
    return run ? { site: siteOf(tab.url), text: tab.title, picture: tab.picture, run, tab: tab.id } : null;
  }

  const isMoved = () => moved !== '' && liveRun(runs) === moved;

  /** Asks whether the run at work went on in the server browser: that happens only while no page of the app is there. */
  async function askMoved() {
    const run = liveRun(runs);
    if (!run || ended || !surface.chatClient?.controls) return;
    const { browser } = await surface.chatClient.controls(chat);
    if (ended) return;
    moved = browser?.chosen_by === 'away' ? run : '';
    paint();
  }
  const onBack = () => { if (!document.hidden) void askMoved().catch(warn); };

  /** The tab of this chat the person has control of, as far as this window knows. */
  const held = () => tabsOfChat(tabs, chat).find((tab) => tab.control && tab.control.since > sent);

  function paint() {
    if (ended) return;
    if (!surface.isConnected || surface.dataset.session !== chat) { destroy(); return; }
    shown = what();
    const next = shown ? cardPlace([...list.children], shown.run, runs) : undefined;
    if (next === undefined) { card.remove(); return; }
    const text = JSON.stringify([shown.site, shown.text, shown.picture, shown.busy, shown.link]);
    if (text !== drawn) {
      drawn = text;
      const words = document.createElement('span');
      words.className = 'chat-browser-words';
      words.append(Object.assign(document.createElement('span'), { className: 'chat-browser-title', textContent: shown.site }),
        Object.assign(document.createElement('span'), { className: 'chat-browser-hint', textContent: shown.text || '' }),
        Object.assign(document.createElement('span'), { className: 'chat-browser-open', textContent: shown.link ? 'Open the page here' : 'Show the browser' }));
      show.replaceChildren(pictureBox(shown.picture), words);
      card.toggleAttribute('data-busy', Boolean(shown.busy));
    }
    const tab = held();
    const away = isMoved();
    show.hidden = away;
    control.hidden = !tab && !away;
    // A website's chat may not change which browser the agent uses.
    back.hidden = away && Boolean(door().website);
    back.textContent = away ? 'Bring it back' : 'Hand back';
    if (away) says.textContent = MOVED;
    else if (tab) says.textContent = controlText(overlayLook(tab.look).name, tab.control.line);
    // Moving it drops the focus, so it moves only when it stands elsewhere.
    if (card.parentElement !== list || card.nextElementSibling !== next) {
      const focused = card.contains(document.activeElement) ? document.activeElement : null;
      list.insertBefore(card, next);
      focused?.focus({ preventScroll: true });
    }
  }

  let reading = 0;
  async function read() {
    const turn = ++reading;
    const { tabsOf } = await import('../../pages/agent/browser/page.js');
    const all = await tabsOf(agentId, userId);
    if (turn !== reading || ended) return;
    tabs = all;
    paint();
  }
  const onTabs = ({ detail }) => { if (detail.agentId === agentId) void read().catch(warn); };
  const onDoing = ({ detail }) => {
    if (detail.agentId !== agentId || detail.chat !== chat) return;
    doing = detail.text;
    paint();
  };
  const onSignIn = async ({ detail }) => {
    if (detail.agentId !== agentId) return;
    const { signInOf } = await import('../../pages/agent/browser/page.js');
    if (!ended) signIn.show(signInOf(agentId, userId, chat));
  };
  const onSent = () => { sent = Date.now(); paint(); };
  const warn = (error) => console.warn('browser:', error?.message);
  document.addEventListener('agent-browser:tabs', onTabs);
  document.addEventListener('agent-browser:doing', onDoing);
  document.addEventListener('agent-browser:sign-in', onSignIn);
  void onSignIn({ detail: { agentId } }).catch(warn);
  surface.addEventListener('chat:sent', onSent);
  document.addEventListener('visibilitychange', onBack);
  window.addEventListener('online', onBack);
  const follow = new MutationObserver(paint);
  follow.observe(list, { childList: true });
  // A chat that closes without another one opening changes no row.
  const session = new MutationObserver(paint);
  session.observe(surface, { attributes: true, attributeFilter: ['data-session'] });
  void read().catch(warn);

  function destroy() {
    if (ended) return;
    ended = true;
    document.removeEventListener('agent-browser:tabs', onTabs);
    document.removeEventListener('agent-browser:doing', onDoing);
    document.removeEventListener('agent-browser:sign-in', onSignIn);
    surface.removeEventListener('chat:sent', onSent);
    document.removeEventListener('visibilitychange', onBack);
    window.removeEventListener('online', onBack);
    follow.disconnect();
    session.disconnect();
    stage?.close();
    card.remove();
    if (surface.chatBrowser === api) surface.chatBrowser = null;
  }
  const api = {
    /** This chat's tabs, the one used last first; `fresh` waits for new pictures where the browser runs. */
    async tabs(fresh = false) {
      const { tabsOf } = await import('../../pages/agent/browser/page.js');
      return tabsOfChat(await tabsOf(agentId, userId, fresh ? chat : ''), chat);
    },
    open: (tab) => open({ tab }),
    follow: (link) => open({ link }),
  };
  surface.chatBrowser = api;
  let asked = '';
  return {
    runs(items) {
      runs = items;
      paint();
      const run = liveRun(runs);
      if (run && run !== asked) void askMoved().catch(warn);
      asked = run;
    },
    destroy,
  };
}
