// What an outside agent's link opens (docs/outside-agents/handover.md 6.2): only what waits for the
// person in that chat, drawn by the chat's own panels, and a way to the whole chat. It loads none
// of the chat. Once nothing waits it says so; what is asked next appears by itself.
import { mountPanels } from '../chat/panels/panels.js';
import { decisions } from '../chat/core/decisions.js';
import { credentialRequest, accessRequest, siteRequest } from '../chat/core/app-control.js';
import { continueCard } from '../chat/session/outside-chat.js';

const RECHECK_MS = 4000;

/**
 * Shows chat `sessionId` in `host`. `title(name)` gives the heading's content while something
 * waits; `full` is the element that leads to the whole chat; `failed(error)` hears a failed first
 * read, and every refusal after it. Returns `stop()`.
 */
export function showPanels(host, { sessionId, me, request, warning = '', title, full, failed }) {
  const heading = document.createElement('h1');
  const text = document.createElement('p');
  text.className = 'handover-quiet';
  // The panels find their place and the warning above a secret through this element.
  const surface = document.createElement('div');
  surface.className = 'handover-panels';
  surface.secretWarning = warning;
  const list = document.createElement('div');
  surface.append(list);
  heading.tabIndex = -1;
  host.replaceChildren(heading, text, surface, full);

  let stopped = false, asked = 0, drawn = 0, seen = false, held = '', card = null, state = null, timer = 0;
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

  const say = (next, content, line) => {
    text.textContent = line;
    if (state === next) return;
    const first = state === null;
    state = next;
    heading.replaceChildren(...content);
    surface.hidden = next !== 'waiting';
    // The panel that held the focus has gone.
    if (!first && next !== 'waiting') heading.focus();
  };

  function draw(data) {
    const name = data.session?.outside_agent?.name || 'your assistant';
    const mine = data.access?.can_control !== false;
    const runs = mine ? (data.runs || []) : [], components = mine ? (data.components || []) : [];
    const view = mine ? data.app_view : null;
    const asks = [credentialRequest(view, me), accessRequest(view, me), siteRequest(view, me)];
    panels.runs(runs);
    panels.components(components);
    [panels.credential, panels.access, panels.site].forEach((show, index) => show(asks[index], sessionId));
    const next = mine ? data.outside?.held || '' : '';
    if (next !== held) {
      held = next;
      card?.remove();
      card = held ? continueCard({ name, sessionId, held, request: ask, refresh: () => void check() }) : null;
      if (card) surface.prepend(card);
    }
    if (runs.some((run) => run.pending?.can_decide !== false) || components.length || asks.some(Boolean) || held) {
      seen = true;
      say('waiting', title(name), '');
    } else if (seen) {
      say('done', ['All done'], `Go back to ${name} and say that you are done.`);
    } else {
      say('nothing', ['Nothing is waiting for you'], `You can go back to ${name}.`);
    }
  }

  async function check() {
    if (stopped) return;
    const mine = ++asked;
    let data;
    try {
      data = await request('/sessions/' + encodeURIComponent(sessionId) + '?view=panels');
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
    document.removeEventListener('visibilitychange', look);
    panels.destroy();
  }
  timer = setInterval(look, RECHECK_MS);
  document.addEventListener('visibilitychange', look);
  void check();
  return stop;
}
