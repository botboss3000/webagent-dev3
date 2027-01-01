'use strict';

// The app's data table: header, rows and footer at one height, and columns that follow the width
// of the table's own view (beside an open chat too), not the window's. The styles are in
// data-table.css, loaded by index.html for every page.
//
//   const table = createDataTable({
//     id: 'keys', label: 'Keys',
//     columns: [
//       {key: 'name', label: 'Name', main: true, value: row => row.name},
//       {key: 'uses', label: 'Uses', width: 64, align: 'right', keep: true, value: row => row.uses},
//       {key: 'added', label: 'Added', width: 110, value: row => row.added},
//       {key: 'more', width: 32, end: true, value: row => button},   // optional: stays at the right
//     ],
//     rows, rowKey: row => row.id,
//     detail: row => element,         // optional: what pressing a row opens under it
//     footer: [button],               // optional
//   });
//   host.append(table.element);  table.setRows(next);  table.destroy();
//
// The main column takes the room the others leave, at least `min` px. Where the columns don't all fit,
// they scroll sideways between the main column (with a lead before it) and the `end` column, which both
// stay in place. In a narrow view (web/components/narrow) the main column, those marked `keep` and the
// `end` one fill it, and the rest wait off to the side. As they scroll in, the main column gives way
// down to a part of the view, so there is room to see them.
//
// A column's header is dragged to give the column another place (column-order.js). The order is kept in
// this browser under the table's `id`, or its label, and a button at the far right of the header puts the
// app's own order back. The main column and the `end` one stay where they are. In a narrow view, as many
// columns fill it at rest as are marked `keep`: the first ones, whichever they are by then.
//
// The table has no box of its own. Put it in a card, or straight on the page.
//
// A table that draws its own rows (web/components/models/model-table.js) uses fitDataTable alone.

import { isNarrow } from '../narrow/narrow.js';
import { unfold } from '../motion/motion.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';
import { arrangeCells, columnOrder, moveColumns } from './column-order.js';

const GAP = 2;          // --dt-gap
const LEAST = 120, SHARE = 0.42;   // how far the main column gives way in a narrow view: to this part of it, and no less than LEAST

const px = widths => widths.map(width => width + 'px').join(' ');
const room = widths => widths.reduce((sum, width) => sum + width + GAP, 0);

/** Sets the columns of a `.datatable-list` and follows its width.
 *  lead: width of a column before the main one, or 0; min: the main column's least width;
 *  keep: widths of the columns right after it; extra: widths of the rest, in cell order;
 *  end: width of a last column that stays at the right, or 0. The cells that stay in place carry
 *  .datatable-lead, .datatable-main and .datatable-end.
 *  Returns {setWidths({keep, extra}), showExtra(on), update(), destroy()}: setWidths after the columns
 *  changed places; showExtra(false) leaves the extra columns out and shows only those in `stay`
 *  (their widths; `keep` unless given), for a view of the table that has nothing in the rest. */
export function fitDataTable(list, {lead = 0, min = 200, keep = [], extra = [], end = 0, stay = keep} = {}) {
  list.classList.add('datatable-list');
  list.style.setProperty('--dt-last', end ? end + 'px' : '');
  list.style.setProperty('--dt-pin-right', end ? 'calc(' + end + 'px + var(--dt-end))' : '0px');
  let shown = extra.length > 0, always = 0, laid = '', least = min, most = 0, shift = -1;
  const lay = () => {
    const first = shown ? keep : stay, rest = shown ? extra : [];
    list.classList.toggle('no-extra', !shown);
    list.style.setProperty('--dt-main', [lead ? lead + 'px' : '', 'minmax(0, 1fr)', px(first)].filter(Boolean).join(' '));
    list.style.setProperty('--dt-extra', px(rest));
    list.style.setProperty('--dt-extra-w', room(rest) + 'px');
    always = (lead ? lead + GAP : 0) + room([...first, ...(end ? [end] : [])]);
    laid = '';
  };
  lay();
  // How far the main column has given way: as far as the view is scrolled, until it has its least width.
  const giveWay = () => {
    const by = Math.max(0, list.scrollLeft), next = Math.round(Math.min(by, most));
    if (next !== shift) { shift = next; list.style.setProperty('--dt-shift', next + 'px'); }
  };
  const update = () => {
    const width = list.clientWidth;
    if (!width) return;     // hidden: keep the last layout
    const narrow = isNarrow(width);
    least = narrow ? Math.min(min, Math.max(LEAST, Math.round(width * SHARE))) : min;
    if (laid !== narrow + ' ' + least) {
      laid = narrow + ' ' + least;
      list.style.setProperty('--dt-least', least + 'px');
      list.style.setProperty('--dt-need', always + least + 'px');
    }
    if (narrow !== list.classList.contains('is-narrow')) {
      list.classList.toggle('is-narrow', narrow);
      list.scrollLeft = 0;
    }
    const row = list.querySelector('.datatable-row'), style = row && getComputedStyle(row);
    const insets = style ? (parseFloat(style.paddingLeft) || 0) + (parseFloat(style.paddingRight) || 0) : 0;
    most = narrow && !list.classList.contains('no-extra') ? Math.max(0, width - insets - always - least) : 0;
    giveWay();
    list.classList.toggle('is-fitting', list.scrollWidth <= width + 1);
  };
  const observer = typeof ResizeObserver === 'function' ? new ResizeObserver(update) : null;
  observer?.observe(list);
  list.addEventListener('scroll', giveWay, {passive: true});
  // A row that opens, closes or moves changes the list's layout, also when the list keeps its height.
  const rows = typeof MutationObserver === 'function' ? new MutationObserver(update) : null;
  rows?.observe(list, {childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'hidden']});
  update();
  return {
    update,
    setWidths(next) { keep = next.keep; extra = next.extra; lay(); update(); },
    showExtra(on) { shown = on && extra.length > 0; lay(); update(); },
    destroy() { observer?.disconnect(); rows?.disconnect(); list.removeEventListener('scroll', giveWay); },
  };
}

const el = (tag, className, role = '') => {
  const element = document.createElement(tag);
  element.className = className;
  if (role) element.setAttribute('role', role);
  return element;
};
const fill = (host, content) => {
  if (content == null || content === '') host.textContent = '—';
  else host.append(content instanceof Node ? content : String(content));
};

/** A whole table; see the top of this file. lead(row) draws a small cell before the main one. */
export function createDataTable({id = '', label = '', columns = [], rows = [], rowKey = row => row.id, lead = null, min = 200, detail = null, empty = 'Nothing here yet', footer = []} = {}) {
  const main = columns.find(column => column.main) || columns[0];
  const others = columns.filter(column => column !== main);
  const end = others.find(column => column.end), between = others.filter(column => column !== end);
  const usual = [...between.filter(column => column.keep), ...between.filter(column => !column.keep)];
  const kept = between.filter(column => column.keep).length;
  const width = column => Math.max(32, Number(column.width) || 80);
  const name = id || label.toLowerCase().replace(/\W+/g, '-');
  const order = usual.length > 1 && name ? columnOrder(name, usual.map(column => column.key)) : null;
  // The columns between the main one and the last, in their order now.
  const placed = () => (order ? order.get().map(key => usual.find(column => column.key === key)) : usual);
  const widths = () => { const all = placed().map(width); return {keep: all.slice(0, kept), extra: all.slice(kept)}; };
  const pinned = Math.max(end ? width(end) : 0, order ? 28 : 0);   // room for the reset button

  const element = el('div', 'datatable datatable-plain' + (lead ? ' has-lead' : ''));
  const list = el('div', '', 'table');
  if (label) list.setAttribute('aria-label', label);
  element.append(list);
  const fit = fitDataTable(list, {lead: lead ? 20 : 0, min, ...widths(), end: pinned});
  const open = new Set();

  const cell = (column, role) => {
    const box = el('span', 'datatable-cell' + (column === main ? ' datatable-main is-main' : column === end ? ' datatable-end' : '') + (usual.includes(column) && !column.keep ? ' datatable-extra' : ''), role);
    if (usual.includes(column)) box.dataset.col = column.key;
    if (column.align) box.dataset.align = column.align;
    return box;
  };
  const head = el('div', 'datatable-item datatable-head datatable-row', 'row');
  if (lead) head.append(el('span', 'datatable-lead'));
  const mover = order ? moveColumns(list, order, next => { arrangeCells(list, next); fit.setWidths(widths()); }) : null;
  // The last cell where there is no `end` column: the reset button's in the header, empty in a row.
  const last = role => el('span', 'datatable-cell datatable-end', role);
  for (const column of [main, ...placed(), ...(end ? [end] : [])]) {
    const box = cell(column, 'columnheader');
    box.textContent = column.label || '';
    if (column.title) box.title = column.title;
    if (order && usual.includes(column)) box.dataset.move = '';
    head.append(box);
  }
  if (order) {
    if (!end) head.append(last('columnheader'));
    head.lastChild.classList.add('has-reset');
    head.lastChild.append(mover.resetButton());
  }

  function rowOf(row) {
    const key = rowKey(row);
    const item = el('div', 'datatable-item');
    const line = el('div', 'datatable-row', 'row');
    if (lead) { const box = el('span', 'datatable-lead'); box.append(lead(row) || ''); line.append(box); }
    for (const column of [main, ...placed(), ...(end ? [end] : [])]) {
      const box = cell(column, 'cell'), value = column.value ? column.value(row) : row[column.key];
      if (column === main && detail) {
        const button = el('button', 'datatable-open');
        button.type = 'button';
        fill(button, value);
        button.addEventListener('click', event => { requestTouchVibration(event); toggle(!open.has(key)); unfold(body, open.has(key)); });
        box.append(button);
      } else fill(box, value);
      if (typeof value === 'string') box.title = value;
      line.append(box);
    }
    if (order && !end) line.append(last('cell'));
    item.append(line);
    if (!detail) return item;
    const body = el('div', 'datatable-body');
    body.hidden = true;
    item.append(body);
    const toggle = on => {
      if (on) open.add(key); else open.delete(key);
      if (on && !body.childNodes.length) body.append(detail(row) || '');
      body.hidden = !on;
      item.classList.toggle('is-open', on);
      line.querySelector('.datatable-open').setAttribute('aria-expanded', String(on));
    };
    toggle(open.has(key));
    return item;
  }
  /** Draws these rows instead; a row that was open stays open. */
  function setRows(next) {
    const keys = new Set(next.map(rowKey));
    for (const key of open) if (!keys.has(key)) open.delete(key);
    const nothing = el('div', 'datatable-empty');
    nothing.textContent = empty;
    list.replaceChildren(head, ...(next.length ? next.map(rowOf) : [nothing]));
    fit.update();
  }
  setRows(rows);
  mover?.dress();
  if (footer.length) {
    const foot = el('div', 'datatable-foot'), line = el('div', 'datatable-foot-row');
    line.append(...footer);
    foot.append(line);
    element.append(foot);
  }
  return {element, setRows, destroy: () => { fit.destroy(); mover?.destroy(); }};
}
