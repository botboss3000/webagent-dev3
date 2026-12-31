// The Browser page of an agent (docs/browser-page.md). The browser outlives the page: it goes on
// while the person is in the chat or on another page, and is there again on return. One runs at a
// time; opening another agent's stops it, with its cookies kept for next time.
import { mountPageAssets } from '../../../shell/page-assets.js';
import { chatOf, takeWanted } from './page-link.js';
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
  if (other && other.element.isConnected) throw new Error('The person has the browser of another agent open. Ask them to open the Browser page of this agent.');
  return browserOf(agentId, userId);
}

/** A link was pressed while the page it leads to is shown already. */
export async function arriveAt(agentId, userId) {
  const view = await browserOf(agentId, userId);
  view?.arrive(takeWanted(agentId));
}

/** Shows this person's browser with the agent in `host`. */
export async function renderBrowser(host, { agentId, userId }) {
  await mountPageAssets(host, import.meta.url, { css: ['browser.css'] });
  const view = await browserOf(agentId, userId);
  if (!view || !host.isConnected) return;
  host.append(view.element);
  view.readAgain();
  document.dispatchEvent(new CustomEvent('agent-browser:shown', { detail: { agentId, element: view.element } }));
  view.arrive(takeWanted(agentId));
}
