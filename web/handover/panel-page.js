// What an outside agent's link opens (docs/outside-agents/handover.md 6.2): only what waits for the
// person in that chat, drawn by the chat's own panels, and a way to the whole chat. It loads none
// of the chat. After the last answer it says so and closes its tab, unless something new is asked.
// The Components page draws the same with sample answers (admin/pages/components/needs-you-demo.js).
import { mountPanels } from '../chat/panels/panels.js';
import { decisions } from '../chat/core/decisions.js';
import { credentialRequest, accessRequest, siteRequest } from '../chat/core/app-control.js';
import { continueCard } from '../chat/session/outside-chat.js';
import { appTile, button, icons, middle, node, unverified } from '../connect/parts.js';
import { installSelectLists } from '../components/select-list/select-list.js';
import { installHoverTips } from '../components/tooltip/tooltip.js';

// Every dropdown and hover text on the page, the whole chat's included, is the app's own.
installSelectLists();
installHoverTips();

const RECHECK_MS = 4000;
const COUNT = 3;

/** Where the person came from, for "Go back to …". */
export const origin = (client) => (client?.checked ? client.host : 'your assistant');

/** What a visitor reads above every field for a secret. */
export const secretWarning = (client) => `What you type here goes to the visitor connection of ${client.checked ? client.host : 'this app'}, not to an account of yours. `
  + 'Only continue if you started this yourself.';

/**
 * Shows chat `sessionId` in `host`. `visitor` puts the warning above fields for secrets; `full` is the
 * element that leads to the whole chat; `failed(error)` hears a failed first read, and every refusal after
 * it. `close()` closes the tab; the page stays where the browser does not allow that. Returns `stop()`.
 */
export function showPanels(host, { sessionId, me, request, visitor = false, full, failed, close = () => window.close() }) {
  const head = node('div', '', 'handover-head');
  const heading = node('h1');
  heading.tabIndex = -1;
  // The panels find their place and the warning above a secret through this element.
  const surface = node('div', '', 'handover-panels');
  const list = node('div');
  surface.append(list);
  const foot = node('div', '', 'handover-foot');
  host.replaceChildren(head, surface, foot, full);

  const chat = '/sessions/' + encodeURIComponent(sessionId);
  let stopped = false, asked = 0, drawn = 0, seen = false, held = '', card = null, state = null, said = '', timer = 0;
  let icon = null, counting = 0, stays = false;
  const ask = async (path, method = 'GET', body) => {
    const answer = await request(path, method, body);
    // An answer of the person's: what waits has changed.
    if (method !== 'GET') void check();
    return answer;
  };
  const panels = mountPanels({
    surface, band: surface, list, sessionId, client: decisions(ask), request: ask, refresh: () => check(),
    transcript: { placeCards() {}, setPanelAnswers() {} }, files: false,
  });

  /** Asked apart, because the app's own site may be slow; the tile keeps its place meanwhile. */
  async function findIcon(client) {
    if (icon !== null || !client.checked) return;
    icon = '';
    const found = await request('/outside-agents/chats/' + encodeURIComponent(sessionId) + '/icon').then((answer) => answer.icon || '', () => '');
    if (found.startsWith('data:image/')) icon = found;
    if (!stopped) head.querySelector('.connect-icon')?.replaceWith(appTile(client, icon));
  }

  function say(next, client, agent, title, lines) {
    const text = JSON.stringify([next, title, client, agent, lines.map((line) => line?.textContent)]);
    if (text === said) return;
    said = text;
    const moved = state !== null && state !== next;
    state = next;
    heading.textContent = title;
    head.replaceChildren(...[icons({ client, agent, icon }), heading, ...lines].filter(Boolean));
    surface.hidden = next !== 'waiting';
    // The panel that held the focus has gone.
    if (moved && next !== 'waiting') heading.focus();
  }

  function endCount() {
    clearTimeout(counting);
    counting = 0;
    foot.replaceChildren();
  }

  /** Counts down and closes the tab; what is asked meanwhile stops it. */
  function count(left) {
    const number = node('b', String(left));
    const line = node('p', 'Closing in ', 'handover-count');
    line.setAttribute('aria-hidden', 'true');
    line.append(number);
    foot.replaceChildren(line, button('Keep this page open', () => { stays = true; endCount(); foot.append(middle('You can close this tab.')); heading.focus(); }));
    const tick = () => {
      left -= 1;
      number.textContent = String(left);
      if (left > 0) { counting = setTimeout(tick, 1000); void check(); return; }
      stays = true;
      close();
      // Still here: the browser closes only tabs that another page opened.
      counting = setTimeout(() => { if (!stopped) { endCount(); foot.append(middle('You can close this tab.')); } }, 300);
    };
    counting = setTimeout(tick, 1000);
  }

  function draw(data) {
    const outside = data.outside || {};
    const client = { name: outside.name || data.session?.outside_agent?.name || 'your assistant', host: outside.host || '', checked: outside.checked === true };
    const agent = outside.agent || null;
    if (visitor) surface.secretWarning = secretWarning(client);
    void findIcon(client);
    const mine = data.access?.can_control !== false;
    const runs = mine ? (data.runs || []) : [], components = mine ? (data.components || []) : [];
    const view = mine ? data.app_view : null;
    const asks = [credentialRequest(view, me), accessRequest(view, me), siteRequest(view, me)];
    panels.runs(runs);
    panels.components(components);
    [panels.credential, panels.access, panels.site].forEach((show, index) => show(asks[index], sessionId));
    const next = mine ? outside.held || '' : '';
    if (next !== held) {
      held = next;
      card?.remove();
      card = held ? continueCard({ name: client.checked ? client.host : client.name, sessionId, held, request: ask, refresh: () => void check() }) : null;
      if (card) surface.prepend(card);
    }
    if (runs.some((run) => run.pending?.can_decide !== false) || components.length || asks.some(Boolean) || held) {
      seen = true;
      stays = false;
      endCount();
      say('waiting', client, agent, `${client.checked ? client.host : 'An app'} needs you`,
        [agent && middle(`For your chat with ${agent.name}`), unverified(client)]);
    } else if (seen) {
      say('done', client, agent, 'All done', [middle(outside.followed ? `${client.checked ? client.host : 'Your assistant'} goes on by itself.`
        : `Go back to ${origin(client)} and say that you are done.`)]);
      if (!counting && !stays) count(COUNT);
    } else {
      say('nothing', client, agent, 'Nothing is waiting for you', [middle(`You can go back to ${origin(client)}.`)]);
    }
  }

  async function check() {
    if (stopped) return;
    const mine = ++asked;
    let data;
    try {
      data = await request(chat + '?view=panels');
    } catch (error) {
      // A lost connection is tried again; a refusal, or a page that never showed anything, is not.
      if (!stopped && (!drawn || [401, 403, 404].includes(error.status))) { stop(); failed(error); }
      return;
    }
    // An answer that a newer one has overtaken is older news.
    if (stopped || mine < drawn) return;
    drawn = mine;
    draw(data);
  }
  const look = () => { if (!document.hidden) void check(); };
  function stop() {
    if (stopped) return;
    stopped = true;
    clearInterval(timer);
    clearTimeout(counting);
    document.removeEventListener('visibilitychange', look);
    panels.destroy();
  }
  timer = setInterval(look, RECHECK_MS);
  document.addEventListener('visibilitychange', look);
  void check();
  return stop;
}
