// The Browser page of an agent (docs/browser-page.md). The browser outlives the page: it goes on
// while the person is in the chat or on another page, and is there again on return. One runs at a
// time; opening another agent's stops it, with its cookies kept for next time.
import { mountPageAssets } from '../../../shell/page-assets.js';
import { createBrowserView } from './view.js';

let running = null;

/** Shows this person's browser with the agent in `host`. */
export async function renderBrowser(host, { agentId, userId }) {
  await mountPageAssets(host, import.meta.url, { css: ['browser.css'] });
  const id = JSON.stringify([userId, agentId]);
  if (running?.id !== id) {
    const previous = running;
    running = { id, view: null };
    const mine = running;
    await previous?.view?.close();
    if (running !== mine) return;
    mine.view = createBrowserView({ id, agent: agentId });
  }
  if (running.view && host.isConnected) host.append(running.view.element);
}
