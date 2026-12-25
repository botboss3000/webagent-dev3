// Guest creations on the Users page: the guest creation log (GET /admin/access/guest-creations,
// docs/guest-accounts.md "Creation log"): attempts per result, the newest entries, and the
// networks and browser ids behind more than one new guest. Collapsed at the top of the page; it
// loads when opened, so the account lists below never wait on it.
import { el, request } from './support.js';

const RESULTS = {
  admitted: 'Admitted',
  admitted_outside: 'Admitted: outside agent',
  agent_busy: 'Refused: agent busy',
  address: 'Refused: address limit',
  browser: 'Refused: browser limit',
  app_wide: 'Refused: app-wide limit',
};
const time = seconds => seconds ? new Date(seconds * 1000).toLocaleString() : '—';
const place = d => [d.city, d.region, d.country].filter(Boolean).join(', ') + (d.asn ? ' · AS' + d.asn : '') || '—';
function system(d) {
  const kind = [d.platform && d.platform.replace(/"/g, ''), d.mobile === '?1' ? 'mobile' : ''].filter(Boolean).join(', ');
  return kind || (d.user_agent ? d.user_agent.slice(0, 60) : '—');
}
// A table in the page's scrolling wrapper; `rows` are arrays of cell text or nodes.
function table(heads, rows) {
  const wrap = el('div', 'members-table-wrap'), t = el('table', 'members-table guest-log-table');
  const head = el('tr');
  for (const label of heads) head.append(el('th', '', label));
  const thead = el('thead'), tbody = el('tbody');
  thead.append(head);
  for (const cells of rows) {
    const tr = el('tr');
    for (const cell of cells) {
      const td = el('td');
      if (cell instanceof Node) td.append(cell); else td.textContent = cell;
      tr.append(td);
    }
    tbody.append(tr);
  }
  t.append(thead, tbody);
  wrap.append(t);
  return wrap;
}
function select(label, options, value) {
  const wrap = el('label', 'guest-log-control', label), input = el('select', 'ac-input ac-config-sel');
  for (const [v, text] of options) { const o = el('option', '', text); o.value = v; input.append(o); }
  input.value = value;
  wrap.append(input);
  return [wrap, input];
}
function stacked(main, sub, title) {
  const cell = el('div');
  cell.append(el('div', '', main));
  if (sub) cell.append(el('div', 'members-user-sub', sub));
  if (title) cell.title = title;
  return cell;
}

export function guestLogSection() {
  const section = el('details', 'members-section guest-log');
  const title = el('summary', 'members-policy-title guest-log-summary', 'Guest creations');
  section.append(title);
  const [daysWrap, days] = select('Last', [['1', '1 day'], ['7', '7 days'], ['30', '30 days'], ['90', '90 days'], ['365', '365 days']], '7');
  const [showWrap, show] = select('Show', [['all', 'All attempts'], ['refused', 'Refusals only']], 'all');
  const controls = el('div', 'guest-log-controls');
  controls.append(daysWrap, showWrap);
  const body = el('div');
  section.append(controls, body);
  async function load() {
    body.replaceChildren(el('p', 'members-loading', 'Loading guest creations…'));
    try {
      const data = await request('/admin/access/guest-creations?days=' + days.value + '&limit=50&refused=' + (show.value === 'refused'));
      body.replaceChildren(el('p', 'members-user-sub', 'Each new guest sign-in from the app, a website widget or an outside agent, admitted or refused by a daily limit (repeated refusals within an hour share one row). Detail is kept ' + data.detail_days + ' days, then daily counts for ' + data.count_days + ' days.'));
      const chips = el('div', 'guest-log-chips');
      for (const [key, label] of Object.entries(RESULTS)) {
        const chip = el('span', 'members-section-count guest-log-chip', label + ': ' + (data.outcomes[key] || 0));
        chips.append(chip);
      }
      body.append(chips);
      body.append(el('div', 'guest-log-heading', 'Newest attempts'));
      if (!data.entries.length) body.append(el('p', 'members-empty', 'No guest creations in this period.'));
      else body.append(table(['Time', 'Result', 'Agent', 'Address', 'Location', 'Browser and system', 'Language', 'From'], data.entries.map(d => [
        stacked(time(d.at), d.repeats > 1 ? d.repeats + ' attempts, last ' + time(d.last_at) : ''),
        stacked(RESULTS[d.outcome] || d.outcome, d.user_id || ''),
        d.agent,
        stacked(d.address || '—', d.network || ''),
        place(d),
        stacked(system(d), d.browser_id ? 'Browser id ' + d.browser_id.slice(0, 8) : 'No browser id', d.user_agent || ''),
        d.language ? d.language.split(',')[0] : '—',
        stacked({ widget: 'Widget', outside: 'Outside agent' }[d.via] || 'App', d.site || d.referrer || d.origin || '', d.referrer || ''),
      ])));
      body.append(el('div', 'guest-log-heading', 'Networks with several attempts'));
      if (!data.networks.length) body.append(el('p', 'members-empty', 'No network has more than one entry in this period.'));
      else body.append(table(['Network', 'Attempts', 'Admitted', 'Addresses', 'Browser ids', 'Agents', 'Last', 'Location'], data.networks.map(g => [
        g.sample.network || '—', String(g.attempts), String(g.admitted), String(g.addresses), String(g.browsers), String(g.agents), time(g.last), place(g.sample),
      ])));
      body.append(el('div', 'guest-log-heading', 'Browser ids with several attempts'));
      if (!data.browsers.length) body.append(el('p', 'members-empty', 'No browser id has more than one entry in this period.'));
      else body.append(table(['Browser id', 'Attempts', 'Admitted', 'Addresses', 'Networks', 'Agents', 'Last', 'Browser and system'], data.browsers.map(g => [
        (g.sample.browser_id || '—').slice(0, 8), String(g.attempts), String(g.admitted), String(g.addresses), String(g.networks), String(g.agents), time(g.last), system(g.sample),
      ])));
    } catch (error) {
      body.replaceChildren(el('p', 'members-empty', 'Guest creations unavailable: ' + error.message));
    }
  }
  days.onchange = load;
  show.onchange = load;
  let loaded = false;
  section.addEventListener('toggle', () => {
    if (section.open && !loaded) { loaded = true; load(); }
  });
  return section;
}
