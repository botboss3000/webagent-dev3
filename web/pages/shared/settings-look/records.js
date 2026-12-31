'use strict';
// Record pages in the settings look: a title over cards of records (saved approvals, recorded
// actions, notes, members, guests, connections …). A record list's rows open in place (open rows);
// its card says when it is loading, empty or failed. Styles: records.css.
import { createConfigList } from '../../../components/config-rows/config-rows.js';
import { createDataTable } from '../../../components/data-table/data-table.js';
import { createExpandList } from '../../../components/expand-list/expand-list.js';
import { requestTouchVibration } from '../../../components/vibrate/vibrate.js';
import { createOpenRow } from './open-rows.js';
import { lookHero } from './settings-look.js';

const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), { className, textContent: text });
export const when = (seconds) => (seconds ? new Date(seconds * 1000).toLocaleString([], { dateStyle: 'short', timeStyle: 'short' }) : '');

/** Makes `host` a record page titled `title`; returns the column the cards go in. */
export function recordsPage(host, title) {
  const page = node('div', 'records-page');
  const stack = node('div', 'grid grid-one');
  page.append(lookHero(page, title), stack);
  host.replaceChildren(page);
  return stack;
}

/** A card titled `title` in `stack`, with a status line: say(text, failed). */
export function recordCard(stack, title) {
  const card = node('section', 'card record-card');
  const line = node('p', 'card-hint');
  line.setAttribute('role', 'status');
  card.append(node('h2', 'card-title', title), line);
  stack.append(card);
  return {
    card,
    say(text, failed = false) {
      line.textContent = text;
      line.classList.toggle('is-error', failed);
    },
  };
}

export function recordBadge(text, tone = '') {
  const badge = node('span', 'badge record-badge', text);
  if (tone) badge.dataset.tone = tone;
  return badge;
}

/** A plain row in `list`: a title and a hint, no control. */
export function textRow(list, title, hint) {
  const row = node('div', 'list-row cfr-row cfr-no-hover');
  const text = node('div', 'list-text');
  text.append(node('div', 'list-title', title), node('div', 'list-hint', hint));
  row.append(text);
  list.append(row);
  return { row };
}

/** The buttons under a card: set([[label, run] | null …]) replaces them. */
export function recordFoot(card) {
  const foot = node('div', 'record-foot');
  card.append(foot);
  return {
    set(actions) {
      foot.replaceChildren(...actions.filter(Boolean).map(([label, run]) => {
        const button = node('button', 'btn btn-sm', label);
        button.type = 'button';
        button.addEventListener('click', (event) => { requestTouchVibration(event); run(event); });
        return button;
      }));
    },
  };
}

// A card's made.button(label, tone, run): a button that reloads the card once `run` resolves to anything but null.
const reloads = (made) => (label, tone, run) => {
  const button = node('button', tone === null ? 'actions-btn' : 'btn btn-sm ' + tone, label);
  button.type = 'button';
  button.addEventListener('click', async (event) => {
    requestTouchVibration(event);
    button.disabled = true;
    try {
      if ((await run()) !== null) { await made.load(); return; }
    } catch (error) {
      made.say(error.message, true);
    }
    button.disabled = false;
  });
  return button;
};

/**
 * A card with a data table (components/data-table) of records: `read(made)` returns its rows, and
 * `table` holds createDataTable's options, or makes them once the first rows are read. A row that was open stays
 * open over a reload. made.button and made.load are those of recordList.
 */
export function recordTable(stack, title, { current, read, table: options }) {
  const made = recordCard(stack, title);
  let table = null;
  made.button = reloads(made);
  made.load = async () => {
    let rows;
    try {
      rows = await read(made);
    } catch (error) {
      if (current()) made.say('Could not be loaded: ' + error.message, true);
      return;
    }
    if (!current()) return;
    if (table) { table.setRows(rows); return; }
    table = createDataTable({ label: title, rows, ...(typeof options === 'function' ? options() : options) });
    made.card.append(table.element);
  };
  made.say('Loading…');
  made.load();
  return made;
}

/**
 * A card listing records: `draw(made)` adds them with made.open({id, title, hint, badge, tone,
 * build}) (rows that open in place; with `expand`, it returns the tasks for an expand list instead)
 * and made.button(label, tone, run) makes a button that reloads the list once `run` resolves (to
 * anything but null). `current()` says whether the page still shows; a row open before a reload
 * opens again. made.load() reloads.
 */
export function recordList(stack, title, { current, draw, expand = false }) {
  const made = recordCard(stack, title);
  const list = expand ? null : createConfigList(made.card, { label: title });
  const tasks = expand ? createExpandList({ label: title, defaultOpen: (task) => task.status === 'need-help' }) : null;
  list?.classList.add('mode-list');
  let drawn = 0;
  let open = new Map();
  made.open = ({ id = '', title: name, hint, badge = '', tone = '', build }) => {
    const row = createOpenRow(made.drawn, { id: 'record-' + title.toLowerCase().replace(/\W+/g, '-') + '-' + drawn++, title: name, hint, build });
    if (badge) row.head.append(recordBadge(badge, tone));
    if (id) {
      if (open.get(id)?.classList.contains('expanded')) row.open();
      made.rows.set(id, row.element);
    }
    return row;
  };
  made.button = reloads(made);
  made.load = async () => {
    made.drawn = document.createDocumentFragment();
    made.rows = new Map();
    let found;
    try {
      found = await draw(made);
    } catch (error) {
      if (current()) made.say('Could not be loaded: ' + error.message, true);
      return;
    }
    if (!current()) return;
    if (expand) {
      tasks.update(found);
      if (found.length) made.card.append(tasks.element); else tasks.element.remove();
    } else {
      list.replaceChildren(made.drawn);
    }
    open = made.rows;
  };
  made.say('Loading…');
  made.load();
  return made;
}

export const meta = (...parts) => node('p', 'record-meta', parts.filter(Boolean).join(' · '));
export const label = (text) => node('h3', 'record-label', text);
export const json = (value) => node('pre', 'record-json', JSON.stringify(value ?? {}, null, 2));

/** A row of buttons at a record's end (falsy entries are left out). */
export function buttons(...all) {
  const bar = node('div', 'record-buttons');
  bar.append(...all.filter(Boolean));
  return bar;
}

const PILL_CSS = '/web/components/save-pill/save-pill.css';
/** Loads the save pill's styles once. */
export function linkPill() {
  if (!document.querySelector('link[href="' + PILL_CSS + '"]')) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: PILL_CSS }));
}

/** A settings card: a record card whose status line is a hint, with a config list. */
export function settingCard(stack, title, hint = '') {
  const made = recordCard(stack, title);
  made.say(hint);
  return { ...made, list: createConfigList(made.card, { label: title }) };
}
