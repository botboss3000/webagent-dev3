'use strict';
// The save pill: a small floating pill at the bottom right of a page that is saved as a whole. With a
// member level picker it is always there and names the level; while there are unsaved changes it widens
// to hold Save, with their number and a chevron. The levels, and the changes with an undo each and
// Reset all (a second press confirms), open in the app's popover above it. What blocks Save or made it
// fail shows there too: the number turns red, and pressing Save then opens the list.
// A level that cannot be edited now is greyed there, and pressing it says why.
// It has the save shelf's calls (../save-shelf/save-shelf.js), and asks before leaving as that does.
//
// On a page of the shell it floats over the page column, outside the scroller, so the scroller's edge
// fade never touches it; the page keeps room for it at its end. Elsewhere it sticks to the host's end.
import { icon } from '../icon/icon.js';
import { openPopover } from '../popover/popover.js';
import { explainLevel, guardLeaving, keepRoom } from '../save-shelf/save-shelf.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';

const make = (tag, className, text) => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (tag === 'button') element.type = 'button';
  if (text != null) element.textContent = text;
  return element;
};
const press = (button, run) => button.addEventListener('click', (event) => { requestTouchVibration(event); run(event); });

/** Mounts the pill for `host`. `onSave` and `onReset` return promises. */
export function mountSavePill(host, {onSave, onReset, leavePrompt = 'This page has unsaved changes. Leave it?'}) {
  const el = make('section', 'save-pill is-away'); el.setAttribute('aria-label', 'Saving');
  const levelButton = make('button', 'save-pill-level'); levelButton.hidden = true;
  const levelName = make('span'); levelButton.append(levelName); levelButton.insertAdjacentHTML('beforeend', icon('caret', 14));
  levelButton.setAttribute('aria-haspopup', 'menu'); levelButton.setAttribute('aria-expanded', 'false');
  // `slot` widens from nothing to Save's measured width; `box` keeps Save at its right end meanwhile.
  const slot = make('div', 'save-pill-slot'), box = make('div', 'save-pill-box'), split = make('div', 'save-pill-split');
  const save = make('button', 'save-pill-save'), count = make('span', 'save-pill-count'); count.setAttribute('aria-hidden', 'true');
  save.append(make('span', '', 'Save'), count);
  const more = make('button', 'save-pill-more'); more.insertAdjacentHTML('beforeend', icon('caret', 14));
  more.setAttribute('aria-haspopup', 'dialog'); more.setAttribute('aria-expanded', 'false');
  split.append(save, more); box.append(split); slot.append(box); slot.inert = true;
  el.append(levelButton, slot);

  // What the popover holds for the changes.
  const details = make('div', 'save-pill-details'), head = make('div', 'save-pill-head');
  const title = make('span', 'save-pill-title'), reset = make('button', 'save-pill-reset', 'Reset all');
  const list = make('ul', 'save-pill-list'), problems = make('ul', 'save-pill-problems');
  const result = make('p', 'save-pill-result'); result.setAttribute('role', 'status');
  head.append(title, reset); details.append(head, list, problems, result); details.tabIndex = -1;

  const column = host.closest('.content-body')?.parentElement;
  if (column) { column.classList.add('save-pill-column'); column.append(el); }
  else { el.classList.add('is-inline'); host.append(el); }

  let changes = [], blocked = [], busy = false, gone = false, armTimer = null, level = null, open = null, refusal = null, shown = 0;
  // A null `leavePrompt` (the gallery specimen) skips the leaving guard.
  const stopGuard = leavePrompt ? guardLeaving(host, leavePrompt, () => changes.length > 0) : () => {};
  // The shell keeps a visited page mounted but hidden, and the pill goes with it.
  const seen = new ResizeObserver(() => {
    if (!host.isConnected) { api.destroy(); return; }
    const away = !host.getClientRects().length;
    if (away) { open?.popover.close(); refusal?.close(); }
    el.hidden = away;
  });
  if (column) seen.observe(host);
  // Its layout width, so the slide's scaling doesn't count.
  const width = new ResizeObserver(([{borderBoxSize}]) => slot.style.setProperty('--save-width', borderBoxSize[0].inlineSize + 'px'));
  width.observe(split);

  function toggle(button, content, options) {
    const same = open?.button === button;
    open?.popover.close();
    if (same) return;
    // Anchored to the whole pill, so a press on Save with the list open still saves.
    const popover = openPopover({anchor: el, content, placement: 'above', className: 'save-pill-popover', ...options, onClose: () => {
      if (content.contains(document.activeElement)) button.focus({preventScroll: true});
      button.setAttribute('aria-expanded', 'false'); el.removeAttribute('aria-expanded');
      open = null; disarm(); roomFor();
    }});
    el.removeAttribute('aria-expanded'); button.setAttribute('aria-expanded', 'true');
    open = {button, popover}; roomFor();
    if (content === details) details.focus({preventScroll: true});
  }
  // The round chat button stands above what is open, as it does above the save shelf.
  const roomFor = () => keepRoom(el, open ? open.popover.element.offsetHeight + el.offsetHeight + 28 : 0);
  const showDetails = () => { if (open?.button !== more) toggle(more, details, {label: 'Unsaved changes', width: 360, align: 'end'}); };

  function openLevels() {
    const menu = make('div', 'save-pill-levels');
    for (const {id, name, refusal: refuse} of level.levels) {
      const item = make('button', 'save-pill-choice', name);
      item.setAttribute('role', 'menuitemradio'); item.setAttribute('aria-checked', String(id === level.value));
      item.insertAdjacentHTML('beforeend', icon('check', 16));
      if (refuse?.()) item.setAttribute('aria-disabled', 'true');
      press(item, () => {
        open?.popover.close();
        const why = refuse?.();
        if (why) refusal = explainLevel(levelButton, name, why);
        else if (id !== level.value) level.onChange?.(id);
      });
      menu.append(item);
    }
    menu.addEventListener('keydown', (event) => {
      const items = [...menu.children], step = {ArrowDown: 1, ArrowUp: -1}[event.key];
      if (!step) return;
      event.preventDefault();
      items[(items.indexOf(document.activeElement) + step + items.length) % items.length].focus();
    });
    toggle(levelButton, menu, {role: 'menu', label: level.label || 'Member level to edit', width: 200, align: 'start'});
    if (open) (menu.querySelector('[aria-checked="true"]') || menu.firstChild).focus({preventScroll: true});
  }

  const disarm = () => { clearTimeout(armTimer); delete reset.dataset.armed; reset.textContent = 'Reset all'; };

  function paint() {
    const idle = !changes.length;
    if (idle) { result.textContent = ''; if (open?.button === more) open.popover.close(); }
    el.classList.toggle('has-changes', !idle);
    const away = idle && !level;
    el.classList.toggle('is-away', away); el.inert = away;
    if (column) host.classList.toggle('has-save-pill', !away);
    slot.inert = idle;
    levelButton.hidden = !level;
    if (level) {
      const name = level.levels.find((item) => item.id === level.value)?.name || level.value;
      levelName.textContent = name; levelButton.setAttribute('aria-label', (level.label || 'Member level to edit') + ': ' + name);
    }
    el.classList.toggle('is-busy', busy);
    if (idle) { shown = 0; return; }     // the number stays while Save slides away
    const many = changes.length === 1 ? '1 unsaved change' : changes.length + ' unsaved changes';
    count.textContent = String(changes.length); title.textContent = many;
    if (shown && shown !== changes.length) { count.classList.remove('is-new'); void count.offsetWidth; count.classList.add('is-new'); }
    shown = changes.length;
    save.setAttribute('aria-label', 'Save ' + many.replace('unsaved ', '')); more.setAttribute('aria-label', 'Show ' + many);
    const stuck = blocked.length > 0;
    el.classList.toggle('is-blocked', stuck || !!result.textContent);
    save.disabled = reset.disabled = busy; save.setAttribute('aria-disabled', String(busy || stuck));
    const inside = details.contains(document.activeElement);
    list.replaceChildren(...changes.map((change) => {
      const item = make('li'), undo = make('button', 'save-pill-undo');
      undo.innerHTML = icon('undo', 16); undo.title = 'Undo this change'; undo.setAttribute('aria-label', 'Undo: ' + change.label);
      undo.disabled = busy;
      press(undo, () => act(change.undo));
      item.append(make('span', '', change.label), undo);
      return item;
    }));
    problems.replaceChildren(...blocked.map((message) => make('li', '', message)));
    problems.hidden = !stuck;
    if (open?.button !== more) return;
    if (inside && !details.contains(document.activeElement)) details.focus({preventScroll: true});     // its undo button is gone
    open.popover.place(); roomFor();
  }

  async function act(work) {
    if (busy) return;
    busy = true; result.textContent = ''; paint();
    try { await work(); }
    catch (error) { result.textContent = error.message || 'Request failed'; }
    finally { busy = false; if (!gone) paint(); if (!gone && result.textContent && changes.length) showDetails(); }
  }

  press(levelButton, openLevels);
  press(more, () => toggle(more, details, {label: 'Unsaved changes', width: 360, align: 'end'}));
  press(save, () => { disarm(); if (blocked.length) showDetails(); else act(onSave); });
  press(reset, () => {
    if (!reset.dataset.armed) {
      reset.dataset.armed = '1'; reset.textContent = 'Confirm reset';
      armTimer = setTimeout(disarm, 4000);
      return;
    }
    disarm();
    act(onReset);
  });

  const api = {
    element: el,
    /** `changes`: [{label, undo}]; `problems`: messages that block Save; `result`: how the last Save ended. */
    set(next) {
      const before = result.textContent;
      changes = next.changes || []; blocked = next.problems || [];
      if (next.result !== undefined) result.textContent = next.result;
      paint();
      // News about the changes is shown, not only marked; after a Save, `act` does that.
      if (!busy && changes.length && result.textContent && result.textContent !== before) showDetails();
    },
    /** `{levels: [{id, name, refusal}], value, label, onChange}` shows the picker; null takes it away.
     *  `refusal()` answers `{text, link: {label, href}}` while that level cannot be edited, else null. */
    setLevel(next) { level = next || null; paint(); },
    destroy() { gone = true; clearTimeout(armTimer); open?.popover.close(); refusal?.close(); seen.disconnect(); width.disconnect(); stopGuard(); keepRoom(el, 0); host.classList.remove('has-save-pill'); el.remove(); },
  };
  return api;
}
