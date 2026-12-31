// Which websites the Browser page opens (docs/browser-page.md, "Which websites open"). An agent keeps the
// person to its allowed sites as well: the address bar then offers those instead of taking an address.
// The worker stops visits that lead elsewhere (`personProblem`); the server checks them once more.
import { covers, siteProblem } from './agent-rules.js';

const ANY = '*';
/** The rules of a person nothing is known of yet: nowhere. */
export const NOWHERE = { unrestricted: false, sites: [], blocked: [] };

/** Why the person may not open `url`, or null: { reason, site }. `more` holds further sites, those the
 *  agent was allowed in the chat a tab belongs to. */
export function personProblem(url, { unrestricted, sites, blocked }, more = []) {
  const allowed = more.includes(ANY) ? more.filter((site) => site !== ANY) : more;
  const problem = siteProblem(url, { sites: unrestricted ? [ANY] : [...sites, ...allowed], blocked });
  return problem && { reason: problem.reason, site: problem.site };
}

/** The same in words, for the person. */
export const problemText = ({ reason, site }) => ({
  blocked: `${site} is blocked for this agent, so it was not opened.`,
  not_allowed: `${site || 'This website'} is not one of this agent’s allowed sites, so it was not opened.`,
}[reason] ?? 'This address can’t be opened here.');

/** The rules for the chat `session` ('' for none), read from the app. Fails when they cannot be read. */
export async function readRules(agent, session, csrf) {
  const ask = async () => fetch('/api/v3/browser/page/rules', {
    method: 'POST', credentials: 'same-origin', cache: 'no-store', body: JSON.stringify({ session }),
    headers: { 'content-type': 'application/json', 'x-browser-agent': agent, 'x-csrf-token': await csrf() },
  });
  let answer = await ask();
  if (answer.status === 403) {
    // The token may have changed since; the shell hears of the new one (shell/api.js).
    const me = await fetch('/api/v3/auth/me', { cache: 'no-store' }).then((got) => got.json()).catch(() => ({}));
    if (me.csrf_token && me.csrf_token !== await csrf()) {
      window.dispatchEvent(new CustomEvent('v3-csrf-changed', { detail: { token: me.csrf_token } }));
      answer = await ask();
    }
  }
  if ([401, 403].includes(answer.status)) throw Object.assign(new Error('The browser is not available with this agent.'), { refused: true });
  if (!answer.ok) throw new Error('The app did not say which websites this agent may open. Try again.');
  const { unrestricted, sites, blocked } = await answer.json();
  return { unrestricted: unrestricted === true, sites: sites ?? [], blocked: blocked ?? [] };
}

/** The sites worth offering: not blocked, each once. */
const offered = ({ sites, blocked }) => [...new Set(sites)].filter((site) => !covers(blocked, site));

/**
 * The address bar of an agent that is kept to its sites, in the place of the field `address`: the
 * address as text or, with several sites to choose from, as a button that lists them.
 * `open(url)` opens one, `add(url)` opens one in a new tab. `openMenu` is the app's popover, `arrow` the
 * mark that says the button opens one.
 */
export function createSiteBar({ address, open, add, openMenu, arrow = '' }) {
  const place = Object.assign(document.createElement('button'), { type: 'button', className: 'btn btn-quiet agent-browser-place', hidden: true });
  place.innerHTML = '<span></span>' + arrow;
  place.setAttribute('aria-haspopup', 'menu');
  const text = document.createElement('span');
  text.className = 'agent-browser-place';
  text.hidden = true;
  address.after(place, text);
  let rules = null;
  let url = '';
  let menu = null;

  function draw() {
    const kept = rules && !rules.unrestricted;
    const several = kept && offered(rules).length > 1;
    address.hidden = Boolean(kept);
    place.hidden = !several;
    text.hidden = !kept || several;
    if (place.hidden) menu?.close();
    place.firstChild.textContent = url || 'Choose a website';
    place.setAttribute('aria-label', url ? `${url}, choose another website` : 'Choose a website');
    text.textContent = url;
    place.title = text.title = url;
  }

  function choose(anchor, then) {
    const list = document.createElement('div');
    list.className = 'popover-menu';
    list.setAttribute('role', 'menu');
    const title = Object.assign(document.createElement('div'), { className: 'popover-title', textContent: 'Allowed sites' });
    list.append(title, ...offered(rules).map((site) => {
      const item = Object.assign(document.createElement('button'), { type: 'button', className: 'popover-item' });
      item.setAttribute('role', 'menuitem');
      item.append(Object.assign(document.createElement('span'), { className: 'agent-browser-choice', textContent: site }));
      item.addEventListener('click', () => { menu?.close(); then('https://' + site); });
      return item;
    }));
    menu = openMenu({ anchor, content: list, label: 'Allowed sites', placement: 'auto', align: anchor === place ? 'start' : 'end', width: 320, onClose: () => { menu = null; } });
  }
  place.addEventListener('click', () => choose(place, open));

  return {
    /** Shows the bar for these rules, and tells whether they changed. */
    setRules(next) {
      const changed = JSON.stringify(next) !== JSON.stringify(rules);
      rules = next;
      if (changed) { menu?.close(); draw(); }
      return changed;
    },
    setUrl(next) { if (next !== url) { url = next; draw(); } },
    /** "New tab" pressed at `anchor`; false when the person types an address there instead. */
    newTab(anchor) {
      if (!rules || rules.unrestricted) return false;
      const sites = offered(rules);
      if (sites.length === 1) add('https://' + sites[0]);
      if (sites.length > 1) choose(anchor, add);
      return true;
    },
    /** What an empty page says, or '' when the person may go anywhere. */
    get nothing() {
      if (!rules || rules.unrestricted) return '';
      const sites = offered(rules);
      if (!sites.length) return 'No websites have been allowed for this agent yet. Its owner adds them in Browser Control, under Allowed sites.';
      if (sites.length === 1) return `Nothing is open here. Press + to open ${sites[0]}.`;
      return 'Nothing is open here. Press “Choose a website” above.';
    },
    get closed() { return Boolean(rules && !rules.unrestricted && !offered(rules).length); },
  };
}
