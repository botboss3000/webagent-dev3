// The Browser page of an agent (docs/browser-page.md). The browser outlives the page: it goes on
// while the person is in the chat or on another page, and is there again on return. One runs at a
// time; opening another agent's stops it, with its cookies kept for next time.
import { mountPageAssets } from '../../../shell/page-assets.js';
import { chatOf, takeWanted } from './page-link.js';
import { readTabs } from './client.js';
import { createBrowserView } from './view.js';

let running = null;

/** This person's browser with the agent, started when it is not the one running: its view, or null
 *  when another took its place meanwhile. */
async function browserOf(agentId, userId) {
  const id = JSON.stringify([userId, agentId]);
  if (running?.id !== id) {
    const previous = running;
    const mine = { id, view: null };
    running = mine;
    // Several chats may ask for it at once: they all wait for the same one.
    mine.opening = (async () => {
      await (await previous?.opening)?.close();
      if (running !== mine) return null;
      mine.view = createBrowserView({ id, agent: agentId, chat: chatOf(agentId) });
      return mine.view;
    })();
  }
  return running.opening;
}

/** The person went to another chat; tells the browser when it is the one of that agent. */
export function chatChanged(agentId, userId) {
  if (running?.id === JSON.stringify([userId, agentId])) running.view?.inChat(chatOf(agentId));
}

/** The same for the agent itself (agent-link.js), which never takes the place of a browser the
 *  person is looking at. */
export async function browserForAgent(agentId, userId) {
  const other = running?.id !== JSON.stringify([userId, agentId]) && running?.view;
  if (other && other.element.isConnected) throw Object.assign(new Error('The person has the browser of another agent open. Ask them to open the Browser page of this agent.'), { kind: 'page_other_agent' });
  return browserOf(agentId, userId);
}

/** Another person uses this page now, or nobody (a website's chat): the browser stops at once. */
export function endBrowser() {
  const last = running;
  if (!last) return;
  place = waiting = null;
  last.view?.element.remove();
  // Whoever comes next waits until the cookies are kept for the one who left.
  running = { id: '', view: null, opening: Promise.resolve(last.opening).then(async (view) => { await view?.close(); return null; }) };
}

// The browser is one element: it stands on its page or in a chat. Who loses it to the other is told.
let place = null; // { host, lost }
function put(view, host, agentId, lost) {
  const before = place;
  place = { host, lost };
  if (before && before.host !== host) before.lost();
  host.append(view.element);
  view.readAgain(); // where the person may go can have changed meanwhile
  document.dispatchEvent(new CustomEvent('agent-browser:shown', { detail: { agentId, element: view.element } }));
}

/** The Browser page that waits for its browser while a chat has it: { host, show, agentId }. */
let waiting = null;
const waits = () => Boolean(waiting?.host.isConnected);

/** The tabs of this person's browser with the agent, as client.js keeps them, without starting it;
 *  with `chat` the pictures of that chat's are new ones where they can be. */
export async function tabsOf(agentId, userId, chat) {
  const id = JSON.stringify([userId, agentId]);
  return (running?.id === id && await running.view?.tabs(chat)) || readTabs(id);
}

/** The person gives the tab back in the chat (its card), also before the browser runs again after a reload. */
export async function handBack(agentId, userId, tab) {
  const view = await browserForAgent(agentId, userId);
  await view?.handBack(tab);
}

/** The offer to save a sign-in that stands in a tab of `chat`, or null, from the browser that runs; and its answer. */
const viewOf = (agentId, userId) => (running?.id === JSON.stringify([userId, agentId]) ? running.view : null);
export const signInOf = (agentId, userId, chat) => viewOf(agentId, userId)?.signIn(chat) ?? null;
export const answerSignIn = async (agentId, userId, id, yes) => viewOf(agentId, userId)?.answerSignIn(id, yes);

/** Shows the browser in `host`, a place in a chat, at the tab or link asked for; false when it cannot.
 *  `lost` is called when it goes elsewhere. */
export async function showInChat(host, { agentId, userId, tab, link, lost }) {
  await mountPageAssets(host, import.meta.url, { css: ['browser.css'] });
  if (!host.isConnected) return false; // closed meanwhile, perhaps because the person left
  const view = await browserOf(agentId, userId);
  if (!view || !host.isConnected) return false;
  put(view, host, agentId, lost);
  if (link) view.arrive(link); else if (tab) view.showTab(tab);
  return true;
}

/** The chat closes it: it goes back to the Browser page when that is open, and runs on. */
export function leaveChat(host) {
  if (place?.host !== host) return;
  place = null;
  if (waits()) waiting.show(); else running?.view?.element.remove();
}

/** A link was pressed while the page it leads to is shown already. */
export async function arriveAt(agentId, userId) {
  if (waits() && waiting.agentId === agentId) { waiting.show(); return; }
  const view = await browserOf(agentId, userId);
  view?.arrive(takeWanted(agentId));
}

/** Shows this person's browser with the agent in `host`. */
export async function renderBrowser(host, { agentId, userId }) {
  await mountPageAssets(host, import.meta.url, { css: ['browser.css'] });
  const view = await browserOf(agentId, userId);
  if (!view || !host.isConnected) return;
  waiting = null;
  put(view, host, agentId, () => {
    if (!host.isConnected) return;
    const note = Object.assign(document.createElement('p'), { className: 'card-note', textContent: 'The browser is open in the chat.' });
    const back = Object.assign(document.createElement('button'), { type: 'button', className: 'btn btn-sm', textContent: 'Show it here' });
    const show = () => { note.remove(); back.remove(); void renderBrowser(host, { agentId, userId }); };
    back.addEventListener('click', show);
    host.append(note, back);
    waiting = { host, show, agentId };
  });
  view.arrive(takeWanted(agentId));
}
