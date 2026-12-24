'use strict';

// The Chat designer's Content mode: the whole chat as places (header, message box, Chat options, the
// buttons under each side's messages, a session row's menu and swipe, the website launcher) with the
// controls warehouse beside it (arrangement.js has the rules). At the Operator level a control is
// dragged to another place, or pressed for a menu that moves it, shifts it or puts it back in the
// warehouse. At a lower level a press hides it from that level or shows it. On a phone the warehouse
// is a sheet over the page's lower edge.

import {requestTouchVibration} from '../../../../components/vibrate/vibrate.js';
import {openPopover} from '../../../../components/popover/popover.js';
import {STAGES, ZONE_TITLES} from './designer-model.js';
import {accepts, isFixed, levelHas, move, places, removable, setLevel, step, warehouse} from './arrangement.js';

const GROUPS = [['chat', 'Chat controls'], ['mine', 'Under your messages'], ['replies', 'Under agent messages'], ['menu', 'Session menu'], ['swipe', 'Swipe'], ['launcher', 'Website launcher']];
const HOLD_MS = 250;
const node = (tag, className = '', text = '') => Object.assign(document.createElement(tag), {className, textContent: text});
const press = (label, className, onClick) => {
  const element = node('button', className, label);
  element.type = 'button';
  element.addEventListener('click', event => { requestTouchVibration(event); onClick(element); });
  return element;
};

/**
 * `read()` gives {catalogue, record, order, level, effective, inherited, view, savedAt}; `edit(change)`
 * runs `change(draft, state)` on the draft and redraws. Returns {element, draw}.
 */
export function createContentBoard({read, edit}) {
  const element = node('section', 'cd-content');
  element.setAttribute('aria-label', 'Chat controls');
  const hint = node('p', 'ac-hint cd-content-hint');
  const status = node('p', 'ac-hint cd-content-status');
  status.setAttribute('role', 'status');
  const layout = node('div', 'cd-content-layout');
  const chat = node('div', 'cd-places');
  const store = node('aside', 'cd-warehouse');
  store.setAttribute('aria-label', 'Controls warehouse');
  layout.append(chat, store);
  element.append(hint, status, layout);
  let stage = 'idle';
  let storeOpen = false;
  let drag = null;
  let dragged = 0;

  const at = () => ({view: read().view, stage});
  const title = (group, id) => read().catalogue.controls?.[group]?.[id]?.title || id;
  const say = text => { status.textContent = text; };
  function put(id, group, to, index) {
    let done = false;
    edit((draft, state) => { done = move(draft, state, at(), id, group, to, index); });
    say(done ? title(group, id) + (to ? ' moved.' : ' is in the warehouse.') : title(group, id) + (to ? ' can’t go there.' : ' has to stay in the chat.'));
  }

  function chip(place, id, group) {
    const {catalogue, record, order, level, savedAt} = read();
    const key = group + '.' + id;
    const top = level === order[0];
    const shown = levelHas(catalogue, record, order, level, key);
    const element = press(title(group, id), 'cd-chip', target => {
      if (Date.now() - dragged < 400) return;
      if (top) { openMenu(target, place, id, group); return; }
      if (isFixed(catalogue, key)) { say(title(group, id) + ' is always shown.'); return; }
      if (!levelHas(catalogue, record, order, order[order.indexOf(level) - 1], key)) { say(title(group, id) + ' is hidden from the level above, so it stays hidden here.'); return; }
      edit((draft, state) => setLevel(state.record, order, level, key, !shown));
      say(title(group, id) + (shown ? ' is hidden from this level and those below.' : ' is shown to this level.'));
    });
    element.dataset.control = id;
    element.dataset.group = group;
    if (!top) { element.setAttribute('aria-pressed', String(shown)); element.classList.toggle('is-hidden', !shown); }
    if (!place && savedAt && (catalogue.controls[group][id].added || 0) > savedAt) element.append(node('span', 'cd-new', 'New'));
    return element;
  }

  function openMenu(anchor, place, id, group) {
    const all = places(read().effective, read().view, stage);
    const menu = node('div', 'cd-move-menu');
    let popover = null;
    const add = (label, act, disabled = false) => {
      const item = press(label, 'cd-move-item', () => { popover?.close(); act(); });
      item.setAttribute('role', 'menuitem');
      item.disabled = disabled;
      menu.append(item);
    };
    if (place) {
      const index = place.ids.indexOf(id);
      if (place.ids.length > 1) {
        add('Earlier', () => edit((draft, state) => step(draft, state, at(), id, group, -1)), index === 0);
        add('Later', () => edit((draft, state) => step(draft, state, at(), id, group, 1)), index === place.ids.length - 1);
      }
      add('Back to the warehouse', () => put(id, group, null), !removable(all, id, group, read().view));
    }
    menu.append(node('div', 'cd-move-title', 'Move to'));
    for (const target of all) if (target !== place && target.key !== place?.key && accepts(target, id, group)) {
      const full = target.max && target.ids.length >= target.max && group !== 'launcher';
      add(nameOf(target) + (full ? ' (full)' : ''), () => put(id, group, target.key), full);
    }
    // At a point under the control, not anchored to it: only that keeps a menu near the page's edge on screen.
    const box = anchor.getBoundingClientRect();
    popover = openPopover({point: {x: box.left, y: box.bottom + 6}, content: menu, label: 'Move ' + title(group, id), role: 'menu', width: 260});
  }
  const nameOf = place => (place.cell
    ? (place.component === 'header' ? 'Header' : 'Message box: ' + ZONE_TITLES[place.cell.zone].toLowerCase())
      + ', row ' + place.cell.row + (place.cell.cell ? ', ' + (place.cell.cell === 'center' ? 'centre' : place.cell.cell) : '')
    : place.area === 'launcher' ? 'Launcher: ' + place.title.toLowerCase() : place.title);

  function spot(place) {
    const box = node('div', 'cd-cell cd-spot');
    box.dataset.place = place.key;
    box.dataset.group = place.group;
    box.setAttribute('role', 'group');
    box.setAttribute('aria-label', nameOf(place));
    box.append(...place.ids.map(id => chip(place, id, place.group)));
    if (!place.ids.length) box.append(node('span', 'cd-empty', 'Empty'));
    return box;
  }
  function area(name, ...parts) {
    const box = node('section', 'cd-area');
    box.append(node('h4', 'cd-area-title', name), ...parts);
    return box;
  }
  const titled = place => { const box = node('div', 'cd-line'); box.append(node('span', 'cd-zone-label', place.title), spot(place)); return box; };

  function draw() {
    const {level, order, effective, view, catalogue} = read();
    const top = level === order[0];
    hint.textContent = top
      ? 'Drag a control to another place, or press it for more. Each control has one place, or waits in the warehouse. What Operators see here is everything a lower level can get.'
      : 'Press a control to hide it from this level or show it. Levels below never get more. The order is set at the Operator level.';
    const all = places(effective, view, stage);
    const of = name => all.filter(place => place.area === name);
    const grid = cells => { const box = node('div', 'cd-bar-grid'); box.append(...cells.map(spot)); return box; };
    const filled = cells => { const last = cells.reduce((max, place) => (place.ids.length ? Math.max(max, Number(place.cell.row)) : max), 1); return cells.filter(place => Number(place.cell.row) <= Math.min(3, last + 1)); };
    const stages = node('div', 'cd-views cd-stages');
    stages.setAttribute('role', 'radiogroup');
    stages.setAttribute('aria-label', 'Message box stage');
    for (const [id, label] of STAGES) {
      const item = press(label, 'cd-view', () => { stage = id; draw(); });
      item.setAttribute('role', 'radio');
      item.setAttribute('aria-checked', String(stage === id));
      stages.append(item);
    }
    const zones = ['above', 'left', 'bar', 'right', 'below'].map(zone => {
      const box = node('div', 'cd-zone');
      box.dataset.zone = zone;
      const cells = of('composer').filter(place => place.cell.zone === zone);
      box.append(node('span', 'cd-zone-label', ZONE_TITLES[zone]), ...(zone === 'bar' ? [grid(filled(cells))] : cells.map(spot)));
      return box;
    });
    chat.replaceChildren(
      area('Header', grid(filled(of('header')))),
      area('Session list', ...of('sessions').map(titled)),
      area('Agent message', node('p', 'cd-bubble', 'Here is what I found.'), ...of('replies').map(titled)),
      area('Your message', node('p', 'cd-bubble is-user', 'Thanks! And one more question.'), ...of('mine').map(titled)),
      area('Message box', stages, ...zones),
      area('Chat options panel', ...of('options').map(spot)),
      ...(view === 'widget' ? [area('Website launcher', ...of('launcher').map(titled))] : []));
    // Only what this layout can place: the launcher exists on websites.
    const groups = GROUPS.filter(([group]) => group !== 'launcher' || view === 'widget').map(([group, name]) => [group, name, warehouse(all, catalogue, group)]);
    const count = groups.reduce((sum, [, , ids]) => sum + ids.length, 0);
    const toggle = press('Controls warehouse (' + count + ')', 'cd-warehouse-toggle', () => { storeOpen = !storeOpen; draw(); });
    toggle.setAttribute('aria-expanded', String(storeOpen));
    store.dataset.open = String(storeOpen);
    const body = node('div', 'cd-warehouse-body');
    for (const [group, name, ids] of groups) {
      const box = node('div', 'cd-store');
      box.dataset.place = '';
      box.dataset.group = group;
      box.append(node('span', 'cd-zone-label', name));
      if (ids.length) box.append(...ids.map(id => (top ? chip(null, id, group) : node('span', 'cd-chip is-stored', title(group, id)))));
      else box.append(node('span', 'cd-empty', 'Everything is placed'));
      body.append(box);
    }
    store.replaceChildren(toggle, body);
    if (!count && storeOpen && !drag) storeOpen = false;
  }

  // Drag: a mouse starts on the first move, a finger after a short hold so a swipe still scrolls.
  const clearDrop = () => { for (const box of element.querySelectorAll('.is-drop')) box.classList.remove('is-drop'); };
  function under(x, y) {
    const box = document.elementFromPoint(x, y)?.closest?.('.cd-spot, .cd-store');
    if (!box || !element.contains(box) || box.dataset.group !== drag.group) return null;
    if (!box.dataset.place) return {box, to: null, index: -1};
    const place = places(read().effective, read().view, stage).find(item => item.key === box.dataset.place);
    if (!place || !accepts(place, drag.id, drag.group)) return null;
    const chips = [...box.querySelectorAll('.cd-chip')].filter(item => item.dataset.control !== drag.id);
    const before = chips.findIndex(item => { const r = item.getBoundingClientRect(); return y < r.top || (y <= r.bottom && x < r.left + r.width / 2); });
    return {box, to: place.key, index: before};
  }
  function lift() {
    drag.live = true;
    drag.ghost = drag.chip.cloneNode(true);
    drag.ghost.classList.add('cd-chip-ghost');
    document.body.append(drag.ghost);
    drag.chip.classList.add('is-dragging');
    element.classList.add('is-dragging');
    follow();
  }
  function follow() {
    Object.assign(drag.ghost.style, {left: drag.x + 8 + 'px', top: drag.y + 8 + 'px'});
    clearDrop();
    drag.over = under(drag.x, drag.y);
    drag.over?.box.classList.add('is-drop');
  }
  function end(drop) {
    if (!drag) return;
    const done = drag;
    clearTimeout(done.timer);
    done.ghost?.remove();
    done.chip.classList.remove('is-dragging');
    element.classList.remove('is-dragging');
    clearDrop();
    drag = null;
    if (!done.live) return;
    dragged = Date.now();
    if (drop && done.over) put(done.id, done.group, done.over.to, done.over.index);
  }
  element.addEventListener('pointerdown', event => {
    const target = event.target.closest('.cd-chip[data-control]');
    if (!target || event.button > 0 || read().level !== read().order[0]) return;
    drag = {chip: target, id: target.dataset.control, group: target.dataset.group, pointer: event.pointerId, touch: event.pointerType !== 'mouse',
      startX: event.clientX, startY: event.clientY, x: event.clientX, y: event.clientY, live: false};
    if (drag.touch) drag.timer = setTimeout(() => { if (drag) lift(); }, HOLD_MS);
  });
  const onMove = event => {
    if (!drag || event.pointerId !== drag.pointer) return;
    drag.x = event.clientX; drag.y = event.clientY;
    const far = Math.hypot(drag.x - drag.startX, drag.y - drag.startY) > 5;
    if (!drag.live) { if (!far) return; if (drag.touch) { end(false); return; } lift(); }
    follow();
  };
  const onUp = event => { if (drag && event.pointerId === drag.pointer) end(true); };
  const onCancel = () => end(false);
  // A held finger drags the chip, not the page.
  const onTouch = event => { if (drag?.live) event.preventDefault(); };
  const onKey = event => { if (event.key === 'Escape' && drag?.live) { event.stopPropagation(); end(false); } };
  window.addEventListener('pointermove', onMove);
  window.addEventListener('pointerup', onUp);
  window.addEventListener('pointercancel', onCancel);
  window.addEventListener('keydown', onKey, true);
  element.addEventListener('touchmove', onTouch, {passive: false});
  element.addEventListener('contextmenu', event => { if (event.target.closest('.cd-chip')) event.preventDefault(); });
  return {element, draw};
}
