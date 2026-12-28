'use strict';

// The app's data table: header, rows and footer at one height, and columns that follow the width
// of the table's own view (beside an open chat too), not the window's. The styles are in
// data-table.css, loaded by index.html for every page.
//
//   const table = createDataTable({
//     label: 'Keys',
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
// The table has no box of its own. Put it in a card, or straight on the page.
//
// A table that draws its own rows (web/components/models/model-table.js) uses fitDataTable alone.

import { isNarrow } from '../narrow/narrow.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';

const GAP = 2;          // --dt-gap
const FADE = 32;        // the shared scrollbar's --wa-fade-size
const LEAST = 120, SHARE = 0.42;   // how far the main column gives way in a narrow view: to this part of it, and no less than LEAST

const px = widths => widths.map(width => width + 'px').join(' ');
const room = widths => widths.reduce((sum, width) => sum + width + GAP, 0);

// The side fade is for cells that go on past the edge. Lines, and what an open row shows, end at the
// view's edges, so they stay whole: the shared scrollbar's mask leaves out the bands named here.
function wholeBands(list) {
  const top = list.getBoundingClientRect().top, bands = [];
  // One px of slack at each end: with a zoomed page or a fractional screen scale a line is not where whole
  // px put it, and next to a line there is only a row's own padding.
  const band = (from, height) => { if (height > 0) bands.push(`linear-gradient(#000, #000) 0 ${(from - top - 1).toFixed(2)}px / 100% ${(height + 2).toFixed(2)}px no-repeat`); };
  for (const item of list.children) {
    const rect = item.getBoundingClientRect();
    if (!rect.height) continue;
    if (!item.classList.contains('datatable-item')) { band(rect.top, rect.height); continue; }
    const style = getComputedStyle(item), over = parseFloat(style.borderTopWidth) || 0, under = parseFloat(style.borderBottomWidth) || 0;
    band(rect.top, over);
    band(rect.bottom - under, under);
    const body = item.querySelector(':scope > .datatable-body')?.getBoundingClientRect();
    if (body) band(body.top, body.height);
  }
  return bands.join(', ');
}

/** Sets the columns of a `.datatable-list` and follows its width.
 *  lead: width of a column before the main one, or 0; min: the main column's least width;
 *  keep: widths of the columns right after it; extra: widths of the rest, in cell order;
 *  end: width of a last column that stays at the right, or 0. The cells that stay in place carry
 *  .datatable-lead, .datatable-main and .datatable-end.
 *  Returns {showExtra(on), update(), destroy()}; showExtra(false) leaves the extra columns out, for a
 *  view of the table that has nothing in them. */
export function fitDataTable(list, {lead = 0, min = 200, keep = [], extra = [], end = 0} = {}) {
  list.classList.add('datatable-list');
  // The shared scrollbar fades the side that has more columns past it.
  list.dataset.waFade ??= 'on';
  list.style.setProperty('--dt-main', [lead ? lead + 'px' : '', 'minmax(0, 1fr)', px(keep)].filter(Boolean).join(' '));
  list.style.setProperty('--dt-extra', px(extra));
  list.style.setProperty('--dt-last', end ? end + 'px' : '');
  // The shared fade starts beside the columns that stay in place, not over them.
  list.style.setProperty('--wa-fade-right-at', end ? `calc(var(--dt-end) + ${end}px)` : '0px');
  if (!extra.length) list.classList.add('no-extra');
  list.style.setProperty('--dt-extra-w', room(extra) + 'px');
  const beside = room([...keep, ...(end ? [end] : [])]), always = (lead ? lead + GAP : 0) + beside;
  let laid = '', least = min, most = 0, shift = -1, into = -1;
  // How far the main column has given way: as far as the view is scrolled, until it has its least width.
  // Until then nothing goes under it, so that side has no fade. At rest nothing is cut at the other side
  // either: that fade grows with the scroll (--dt-into), so it stays off the columns that were there.
  const giveWay = () => {
    const by = Math.max(0, list.scrollLeft), next = Math.round(Math.min(by, most));
    if (next !== shift) { shift = next; list.style.setProperty('--dt-shift', next + 'px'); }
    const inside = Math.round(Math.min(by, FADE));
    if (inside !== into) { into = inside; list.style.setProperty('--dt-into', inside + 'px'); }
    const giving = by < most;
    if (giving !== list.classList.contains('is-giving')) list.classList.toggle('is-giving', giving);
  };
  // The tint of the row under the pointer, drawn behind the list too: in the list the fade would take it along.
  const mark = document.createElement('div');
  mark.className = 'datatable-mark';
  mark.setAttribute('aria-hidden', 'true');
  let marked = null;
  const tint = row => {
    marked = row && list.contains(row) ? row : null;
    const colour = marked ? getComputedStyle(marked).getPropertyValue('--dt-tint').trim() : '';
    mark.hidden = !colour;
    if (!colour) return;
    if (mark.nextSibling !== list) list.before(mark);
    const rect = marked.getBoundingClientRect(), top = mark.parentElement.getBoundingClientRect().top;
    mark.style.cssText = `top: ${rect.top - top}px; height: ${rect.height}px; background: ${colour}`;
  };
  const over = event => {
    const row = event.target.closest('.datatable-row');
    const next = row?.closest('.datatable-list') === list ? row : null;
    if (next !== marked) tint(next);
  };
  const leave = () => tint(null);
  const update = () => {
    const width = list.clientWidth;
    if (!width) return;     // hidden: keep the last layout
    const narrow = isNarrow(width);
    least = narrow ? Math.min(min, Math.max(LEAST, Math.round(width * SHARE))) : min;
    if (laid !== narrow + ' ' + least) {
      laid = narrow + ' ' + least;
      list.style.setProperty('--dt-least', least + 'px');
      list.style.setProperty('--dt-need', always + least + 'px');
      list.style.setProperty('--wa-fade-left-at', narrow
        ? `max(var(--dt-text-x) + ${least}px, 100% - var(--dt-end) - ${beside}px - var(--dt-shift, 0px))`
        : `calc(var(--dt-text-x) + ${least}px)`);
    }
    if (narrow !== list.classList.contains('is-narrow')) {
      list.classList.toggle('is-narrow', narrow);
      list.scrollLeft = 0;
    }
    const row = list.querySelector('.datatable-row'), style = row && getComputedStyle(row);
    const insets = style ? (parseFloat(style.paddingLeft) || 0) + (parseFloat(style.paddingRight) || 0) : 0;
    most = narrow && !list.classList.contains('no-extra') ? Math.max(0, width - insets - always - least) : 0;
    giveWay();
    const fits = list.scrollWidth <= width + 1, whole = fits ? '' : wholeBands(list);
    list.classList.toggle('is-fitting', fits);
    if (list.style.getPropertyValue('--wa-fade-whole') !== whole) list.style.setProperty('--wa-fade-whole', whole);
    if (marked) tint(marked);
  };
  const observer = typeof ResizeObserver === 'function' ? new ResizeObserver(update) : null;
  observer?.observe(list);
  list.addEventListener('scroll', giveWay, {passive: true});
  list.addEventListener('pointerover', over);
  list.addEventListener('pointerleave', leave);
  // A row that opens, closes or moves takes its lines along, also when the list keeps its height.
  const rows = typeof MutationObserver === 'function' ? new MutationObserver(update) : null;
  rows?.observe(list, {childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'hidden']});
  update();
  return {
    update,
    showExtra(on) { list.classList.toggle('no-extra', !on || !extra.length); update(); },
    destroy() { observer?.disconnect(); rows?.disconnect(); list.removeEventListener('scroll', giveWay); list.removeEventListener('pointerover', over); list.removeEventListener('pointerleave', leave); mark.remove(); },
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
export function createDataTable({label = '', columns = [], rows = [], rowKey = row => row.id, lead = null, min = 200, detail = null, empty = 'Nothing here yet', footer = []} = {}) {
  const main = columns.find(column => column.main) || columns[0];
  const others = columns.filter(column => column !== main);
  const end = others.find(column => column.end), between = others.filter(column => column !== end);
  const keep = between.filter(column => column.keep), extra = between.filter(column => !column.keep);
  const ordered = [main, ...keep, ...extra, ...(end ? [end] : [])];
  const width = column => Math.max(32, Number(column.width) || 80);

  const element = el('div', 'datatable datatable-plain' + (lead ? ' has-lead' : ''));
  const list = el('div', '', 'table');
  if (label) list.setAttribute('aria-label', label);
  element.append(list);
  const fit = fitDataTable(list, {lead: lead ? 20 : 0, min, keep: keep.map(width), extra: extra.map(width), end: end ? width(end) : 0});
  const open = new Set();

  const cell = (column, role) => {
    const box = el('span', 'datatable-cell' + (column === main ? ' datatable-main is-main' : column === end ? ' datatable-end' : '') + (extra.includes(column) ? ' datatable-extra' : ''), role);
    if (column.align) box.dataset.align = column.align;
    return box;
  };
  const head = el('div', 'datatable-item datatable-head datatable-row', 'row');
  if (lead) head.append(el('span', 'datatable-lead'));
  for (const column of ordered) {
    const box = cell(column, 'columnheader');
    box.textContent = column.label || '';
    if (column.title) box.title = column.title;
    head.append(box);
  }

  function rowOf(row) {
    const key = rowKey(row);
    const item = el('div', 'datatable-item');
    const line = el('div', 'datatable-row', 'row');
    if (lead) { const box = el('span', 'datatable-lead'); box.append(lead(row) || ''); line.append(box); }
    for (const column of ordered) {
      const box = cell(column, 'cell'), value = column.value ? column.value(row) : row[column.key];
      if (column === main && detail) {
        const button = el('button', 'datatable-open');
        button.type = 'button';
        fill(button, value);
        button.addEventListener('click', event => { requestTouchVibration(event); toggle(!open.has(key)); });
        box.append(button);
      } else fill(box, value);
      if (typeof value === 'string') box.title = value;
      line.append(box);
    }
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
  if (footer.length) {
    const foot = el('div', 'datatable-foot'), line = el('div', 'datatable-foot-row');
    line.append(...footer);
    foot.append(line);
    element.append(foot);
  }
  return {element, setRows, destroy: () => fit.destroy()};
}
