'use strict';

// The order of a data table's columns: dragged by their headers, kept in this browser under the
// table's id, and put back to the app's own order by the reset button at the far right of the header.
// The main column and the last one stay in place. data-table.js uses all of this for the tables it
// draws; one that draws its own rows (web/components/models/model-table.js) marks its cells with
// data-col, the movable headers also with data-move, and calls moveColumns itself.

import { wearLook } from '../appearance/panel-look.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';

const PREFIX = 'appcore.data-table.columns.';
const START = 4, HOLD_MS = 300, EDGE = 36, SPEED = 10;

/** `saved` without the keys the table doesn't have, and with those it lacks after their usual neighbour. */
export function mergeOrder(saved, keys) {
  const order = (Array.isArray(saved) ? saved : []).filter((key, index, all) => keys.includes(key) && all.indexOf(key) === index);
  if (!order.length) return [...keys];
  keys.forEach((key, index) => {
    if (order.includes(key)) return;
    const before = keys.slice(0, index).reverse().find(other => order.includes(other));
    order.splice(before ? order.indexOf(before) + 1 : 0, 0, key);
  });
  return order;
}

/** The kept order of the table `id`, whose movable columns are `keys` in the app's own order. */
export function columnOrder(id, keys) {
  let order = [...keys];
  try { order = mergeOrder(JSON.parse(localStorage.getItem(PREFIX + id)), keys); } catch { /* storage is blocked or holds something else */ }
  const usual = () => order.every((key, index) => key === keys[index]);
  const keep = () => {
    try { if (usual()) localStorage.removeItem(PREFIX + id); else localStorage.setItem(PREFIX + id, JSON.stringify(order)); } catch { /* this visit only */ }
  };
  return {
    get: () => [...order],
    usual,
    /** Moves a column to `index` among the others; says whether that changed anything. */
    move(key, index) {
      const next = order.filter(other => other !== key);
      next.splice(Math.max(0, Math.min(index, next.length)), 0, key);
      if (next.every((other, at) => other === order[at])) return false;
      order = next;
      keep();
      return true;
    },
    reset() { order = [...keys]; keep(); },
  };
}

/** Puts every row's cells in `order`: those with a data-col, before the row's last cell. */
export function arrangeCells(list, order) {
  for (const row of list.querySelectorAll('.datatable-row')) {
    const cells = new Map([...row.children].filter(cell => cell.dataset.col).map(cell => [cell.dataset.col, cell]));
    const end = [...row.children].find(cell => cell.classList.contains('datatable-end')) || null;
    for (const key of order) if (cells.has(key)) row.insertBefore(cells.get(key), end);
  }
}

const RESET = '<svg viewBox="0 0 24 24" width="15" height="15" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M3 12a9 9 0 1 0 9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"/><path d="M3 3v5h5"/></svg>';

/**
 * Lets the headers marked data-move in `list` (a .datatable-list) be dragged to another place: at once
 * with a mouse, after a short hold with a finger, so that a swipe still scrolls. With the keyboard,
 * Shift and an arrow move the header in focus, and an arrow alone goes to the next one.
 * `changed(order)` draws the new order. Returns {resetButton(), dress(), destroy()}: a new reset button
 * for a header's last cell, and dress() to call after the header or its order was drawn.
 */
export function moveColumns(list, order, changed) {
  const headers = () => [...list.querySelectorAll('.datatable-head > [data-move]')];
  let held = null; // the press: {key, cell, x, y, id, timer, ghost, line, at, frame}
  let button = null;

  function dress() {
    headers().forEach((cell, index) => { cell.tabIndex = index ? -1 : 0; cell.setAttribute('aria-keyshortcuts', 'Shift+ArrowLeft Shift+ArrowRight'); });
    if (button) button.disabled = order.usual();
  }
  function apply(focus = null) {
    changed(order.get());
    dress();
    if (focus) {
      const cell = headers().find(one => one.dataset.col === focus);
      for (const one of headers()) one.tabIndex = one === cell ? 0 : -1;
      cell?.focus();
    }
  }
  function resetButton() {
    button = document.createElement('button');
    button.type = 'button';
    button.className = 'datatable-reset';
    button.title = 'Put the columns back in their usual order';
    button.setAttribute('aria-label', button.title);
    button.innerHTML = RESET;
    button.disabled = order.usual();
    button.addEventListener('click', event => { event.stopPropagation(); requestTouchVibration(event); order.reset(); apply(); });
    return button;
  }

  // A column dropped while the table was partly scrolled comes out whole from under the ones that stay in place.
  function reveal(key) {
    const box = name => list.querySelector('.datatable-head > ' + name)?.getBoundingClientRect();
    const cell = box('[data-col="' + key + '"]'), main = box('.datatable-main'), end = box('.datatable-end');
    if (!cell || !main) return;
    const hidden = main.right + 2 - cell.left, past = cell.right + 2 - (end ? end.left : list.getBoundingClientRect().right);
    if (hidden > 0) list.scrollLeft -= Math.ceil(hidden);
    else if (past > 0) list.scrollLeft += Math.ceil(Math.min(past, -hidden));
  }

  // The gap nearest to `x`: the index the column would have among the others, and where that is.
  function gapAt(x) {
    const others = headers().filter(cell => cell !== held.cell);
    const index = others.filter(cell => { const box = cell.getBoundingClientRect(); return box.left + box.width / 2 < x; }).length;
    const next = others[index], last = others[index - 1];
    return { index, x: next ? next.getBoundingClientRect().left - 1 : last ? last.getBoundingClientRect().right + 1 : x };
  }
  function show(x, y) {
    const box = list.getBoundingClientRect(), gap = gapAt(x);
    held.at = gap.index;
    held.ghost.style.transform = `translate(${Math.round(x)}px, ${Math.round(y)}px) translate(-50%, -140%)`;
    Object.assign(held.line.style, { left: Math.max(box.left, Math.min(gap.x, box.right - 2)) + 'px', top: box.top + 'px', height: box.height + 'px' });
  }
  // Held near a side, the table scrolls on under the header.
  function roll() {
    if (!held?.ghost) return;
    const box = list.getBoundingClientRect(), main = list.querySelector('.datatable-head > .datatable-main')?.getBoundingClientRect();
    const by = held.x > box.right - EDGE ? SPEED : held.x < (main ? main.right : box.left) + EDGE && list.scrollLeft > 0 ? -SPEED : 0;
    if (by) { list.scrollLeft += by; show(held.x, held.y); }
    held.frame = requestAnimationFrame(roll);
  }
  function lift(event) {
    held.ghost = document.createElement('div');
    held.ghost.className = 'datatable-ghost';
    held.ghost.textContent = held.cell.textContent;
    wearLook(held.ghost, list, 'small');
    held.line = document.createElement('div');
    held.line.className = 'datatable-drop';
    document.body.append(held.line, held.ghost);
    held.cell.classList.add('is-moving');
    document.body.classList.add('datatable-moving');
    if (event) requestTouchVibration(event);
    show(held.x, held.y);
    held.frame = requestAnimationFrame(roll);
  }
  function drop(keep) {
    if (!held) return;
    const { key, cell, timer, ghost, line, at, frame } = held;
    held = null;
    watch(false);
    clearTimeout(timer);
    cancelAnimationFrame(frame);
    if (!ghost) return;
    ghost.remove();
    line.remove();
    cell.classList.remove('is-moving');
    document.body.classList.remove('datatable-moving');
    if (keep && order.move(key, at)) apply();
    if (keep) reveal(key);
  }
  const down = event => {
    const cell = event.target.closest?.('[data-move]');
    if (!cell || event.button > 0 || held || event.target.closest('button, a, input')) return;
    held = { key: cell.dataset.col, cell, x: event.clientX, y: event.clientY, id: event.pointerId, touch: event.pointerType === 'touch' };
    watch(true);
    if (held.touch) held.timer = setTimeout(() => lift(event), HOLD_MS);
  };
  const move = event => {
    if (!held || event.pointerId !== held.id) return;
    if (held.ghost) { event.preventDefault(); held.x = event.clientX; held.y = event.clientY; show(held.x, held.y); return; }
    if (Math.hypot(event.clientX - held.x, event.clientY - held.y) < (held.touch ? 8 : START)) return;
    if (held.touch) { drop(false); return; }   // a swipe, not a hold
    held.x = event.clientX; held.y = event.clientY;
    lift();
  };
  const up = event => { if (held && event.pointerId === held.id) drop(true); };
  const cancel = event => { if (held && event.pointerId === held.id) drop(false); };
  const still = event => { if (held?.ghost && event.cancelable) event.preventDefault(); };
  const noMenu = event => { if (held?.touch) event.preventDefault(); };
  const escape = event => { if (event.key === 'Escape' && held?.ghost) { event.stopPropagation(); drop(false); } };
  // The page is listened to only while a header is held, so a table that is simply removed leaves nothing behind.
  function watch(on) {
    const set = on ? 'addEventListener' : 'removeEventListener';
    document[set]('pointermove', move, { passive: false });
    document[set]('pointerup', up);
    document[set]('pointercancel', cancel);
    document[set]('keydown', escape, true);
  }
  const keys = event => {
    const cell = event.target.closest?.('[data-move]'), step = { ArrowLeft: -1, ArrowRight: 1 }[event.key];
    if (!cell || !step || event.target !== cell || event.altKey || event.ctrlKey || event.metaKey) return;
    event.preventDefault();
    if (event.shiftKey) { if (order.move(cell.dataset.col, order.get().indexOf(cell.dataset.col) + step)) apply(cell.dataset.col); return; }
    const all = headers(), next = all[all.indexOf(cell) + step];
    if (next) { cell.tabIndex = -1; next.tabIndex = 0; next.focus(); }
  };
  list.addEventListener('pointerdown', down);
  list.addEventListener('contextmenu', noMenu);
  list.addEventListener('touchmove', still, { passive: false });
  list.addEventListener('keydown', keys, true);
  return {
    resetButton,
    dress,
    destroy() {
      drop(false);
      list.removeEventListener('pointerdown', down);
      list.removeEventListener('contextmenu', noMenu);
      list.removeEventListener('touchmove', still);
      list.removeEventListener('keydown', keys, true);
    },
  };
}
