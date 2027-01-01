// "Visitors and helper addresses" on the Browser Control page (docs/browser-visitors.md): says whether people
// without an account have a browser with this agent, and finds the other addresses each allowed site asks for.
// The owner's own browser on this page opens the site once; an address is listed only when they press Add.
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';
import { covers } from '../browser/agent-rules.js';
import { ask } from '../browser/door.js';
import { missing, namesIn } from '../browser/needs-rules.js';
import { personProblem, readRules } from '../browser/sites.js';
import { blockRow, listRow, GLOBE_ICON } from './rows.js';
const node = (tag, cls = '', text = '') => {
  const el = document.createElement(tag); el.className = cls; el.textContent = text; return el;
};
const count = (many, one, more) => many + ' ' + (many === 1 ? one : more);

/** Whether the agent works in the browser inside the app, also when it may go on in the server browser. */
const onPage = (settings) => ['page', 'page_server'].includes(settings.browser);

/** What the row says while it is closed. */
export const visitorsLine = (sites, helpers) => (sites.length
  ? `Visitors reach ${count(sites.length, 'site', 'sites')} and ${count(helpers.length, 'helper address', 'helper addresses')}, where their level has Browser Control`
  : 'Visitors have no browser: no sites are listed under Allowed sites');

/** The allowed sites of each agent as this window last saw them saved: one that is new was just added. */
const known = new Map();
/** The newest of these rows; one that a redraw of the page replaced checks nothing any more. */
let newest = null;

/** `helpersRow()` is the row of the Helper addresses setting, whose `_write(text)` puts a new text in the draft. */
export function buildBrowserNeeds({ data, agentId, canEdit, helpersRow, find = async (asked) => (await import('../browser/needs.js')).findNeeds(asked) }) {
  const content = node('div', 'ab-help');
  const saved = () => data.settings?.browser_control || {};
  const lists = () => {
    const blocked = namesIn(saved().block_sites);
    const sites = namesIn(saved().allow_sites).filter((site) => site.includes('.') && !covers(blocked, site));
    return { sites, helpers: namesIn(saved().helper_sites), blocked };
  };
  const row = blockRow({ icon: GLOBE_ICON, name: 'Visitors and helper addresses', desc: '…', content });
  const summary = row.querySelector('.list-hint');
  content.append(
    node('p', 'ac-hint', 'People without an account reach only the allowed sites, also when Unrestricted is on. Whether they have Browser Control at all is set for the Visitor level.'),
    node('p', 'ac-hint', 'Most sites load files from other addresses, and visitors get those only from the helper addresses. Check opens the site once in this browser, as a visitor would see it, and lists what it asked for. Nothing is added before you press Add. Other pages of a site may need more; check again when a site changed.'));
  const list = node('div', 'ab-rows');
  content.append(list);
  let busy = false;

  function siteRow(site) {
    const check = node('button', 'btn btn-sm', 'Check'); check.type = 'button';
    check.setAttribute('aria-label', 'Check what ' + site + ' needs');
    const line = listRow({ icon: GLOBE_ICON, name: site, desc: 'Not checked in this window', control: check });
    line.dataset.site = site;
    line.classList.add('ab-whole-text');
    const say = (text) => { line.querySelector('.list-hint').textContent = text; };
    const found = node('div', 'browser-needs-found');
    found.hidden = true;
    line._check = async () => {
      if (busy || check.disabled) return;
      busy = true;
      check.disabled = true;
      found.hidden = true;
      say('Opening the site to see what it asks for…');
      try {
        const asked = await find({ agent: agentId, site, blocked: lists().blocked });
        offer(missing(asked, lists()));
      } catch (error) { say(error.message); }
      busy = false;
      check.disabled = false;
      check.textContent = 'Check again';
    };
    function offer(hosts) {
      if (!hosts.length) { say('Asks for nothing else than what is listed.'); return; }
      say(`Asks for ${count(hosts.length, 'address', 'addresses')} visitors don’t reach yet.`);
      const add = node('button', 'btn btn-sm btn-primary', 'Add'); add.type = 'button';
      const boxes = hosts.map(({ host, shared }) => {
        const label = node('label', 'browser-needs-host');
        const box = node('input'); box.type = 'checkbox'; box.checked = !shared; box.value = host;
        const text = node('span', '', host);
        if (shared) text.append(node('span', 'browser-needs-warning', 'Anybody can put files at this address. Visitors could reach all of them, not only this site’s.'));
        label.append(box, text);
        box.addEventListener('change', tally);
        return { box, label };
      });
      function tally() {
        const many = boxes.filter(({ box }) => box.checked).length;
        add.disabled = !many;
        add.textContent = many ? 'Add ' + many : 'Add';
      }
      tally();
      add.addEventListener('click', async (event) => {
        requestTouchVibration(event);
        const chosen = boxes.filter(({ box }) => box.checked).map(({ box }) => box.value);
        const text = [...new Set([...namesIn(saved().helper_sites), ...chosen])].join(', ');
        if (text.length > 4000) { say('The list of helper addresses is full (4000 characters). Remove some first.'); return; }
        add.disabled = true;
        try {
          await helpersRow()._write(text);
          found.hidden = true;
          say(`Added ${count(chosen.length, 'helper address', 'helper addresses')}. Press Save to keep it.`);
        } catch (error) { say(error.message); add.disabled = false; }
      });
      found.replaceChildren(...boxes.map(({ label }) => label), add);
      found.hidden = false;
    }
    check.addEventListener('click', (event) => { requestTouchVibration(event); void line._check(); });
    return [line, found];
  }

  let shown = null;
  function draw() {
    const page = onPage(saved());
    row.hidden = !page;
    if (!page) row._closeRow();
    const { sites, helpers } = lists();
    summary.textContent = visitorsLine(sites, helpers);
    const text = JSON.stringify(sites);
    if (text === shown) return;
    shown = text;
    list.replaceChildren(...(canEdit ? sites.flatMap(siteRow) : []));
  }
  draw();

  /** A site that was just added and saved is checked by itself, one after another. */
  async function checkNew() {
    const before = known.get(agentId);
    const { sites } = lists();
    let rules;
    try { rules = await readRules(agentId, '', ask); } catch { if (!before) known.set(agentId, new Set(sites)); return; }
    const may = sites.filter((site) => !personProblem('https://' + site, rules));
    if (newest !== row) return;
    const added = before ? may.filter((site) => !before.has(site)) : [];
    known.set(agentId, new Set(before ? [...sites.filter((site) => before.has(site)), ...added] : sites));
    for (const site of added) {
      if (newest !== row) return;
      await [...list.children].find((line) => line.dataset.site === site)?._check();
      if (row.isConnected && !row.hidden && !row.classList.contains('list-row-open')) row.click();
    }
  }
  newest = row;
  if (canEdit && onPage(saved())) void checkNew();
  const onSaved = (event) => {
    // A re-rendered page drops this copy: stop following once it is gone.
    if (!row.isConnected) return document.removeEventListener('ability-settings-saved', onSaved);
    if (event.detail?.ability === 'browser_control') draw();
  };
  document.addEventListener('ability-settings-saved', onSaved);
  return row;
}
