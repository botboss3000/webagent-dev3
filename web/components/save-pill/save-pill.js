'use strict';
// The save pill: a small floating pill at the bottom right of a page that is saved as a whole. With a
// member level picker it is always there and names the level; while there are unsaved changes it widens
// to hold Save, with their number and a chevron. The levels, and the changes with an undo each and
// Reset all (a second press confirms), open in the app's popover above it. What blocks Save or made it
// fail shows there too: the number turns red, and pressing Save then opens the list.
// A level that cannot be edited now is greyed there, and pressing it says why.
// While there are changes, closing or reloading the tab and in-app links ask before leaving.
//
// On a page of the shell it floats over the page column, outside the scroller, so the scroller's edge
// fade never touches it; the page keeps room for it at its end. Elsewhere it sticks to the host's end.
// `raise` lifts it over a sheet that covers the page's foot.
import { openRoute } from '../../shell/agent-address.js';
import { confirmDialog } from '../confirm-dialog/confirm-dialog.js';
import { icon } from '../icon/icon.js';
import { openPopover } from '../popover/popover.js';
import { popoverStyle } from '../popover/popover-style.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';

const make = (tag, className, text) => {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (tag === 'button') element.type = 'button';
  if (text != null) element.textContent = text;
  return element;
};
const press = (button, run) => button.addEventListener('click', (event) => { requestTouchVibration(event); run(event); });

/** Asks `prompt` before leaving while `pending()` and `host` is on screen; stops itself once
 *  `host` is gone. A sidebar row marked [data-stays] opens no page, so it asks nothing. The shell keeps a visited page mounted but hidden, and it asks nothing then. */
function guardLeaving(host, prompt, pending) {
  const asks = () => pending() && !host.closest('[hidden]');
  const onUnload = (event) => { if (!host.isConnected) { stop(); return; } if (asks()) { event.preventDefault(); event.returnValue = ''; } };
  let approved = false;
  const onClick = async (event) => {
    if (approved) return;
    if (!host.isConnected) { stop(); return; }
    const target = event.target.closest?.('a[href^="#"],[data-href]:not([data-stays])');
    if (!target || !asks()) return;
    const next = target.getAttribute('href') || target.dataset.href || '';
    if (next === '#' + openRoute()) return;
    // The answer comes later, so the click stops here and is sent again once leaving is approved.
    event.preventDefault(); event.stopPropagation();
    if (!await confirmDialog({ title: 'Leave with unsaved changes?', text: prompt, approveLabel: 'Leave', cancelLabel: 'Stay' })) return;
    approved = true;
    try { target.dispatchEvent(new PointerEvent('click', event)); } finally { approved = false; }
  };
  const stop = () => { window.removeEventListener('beforeunload', onUnload); document.removeEventListener('click', onClick, true); };
  window.addEventListener('beforeunload', onUnload); document.addEventListener('click', onClick, true);
  return stop;
}

/** Opens the small dialog beside the level picker that says why level `name` cannot be picked, with
 *  the link to where that is changed. Closing it, or leaving the page, puts the focus back. */
function explainLevel(anchor, name, { text, link }) {
  const box = document.createElement('div'); box.className = 'save-pill-refusal';
  const why = Object.assign(document.createElement('p'), {id: 'save-pill-refusal-text', textContent: text});
  const open = Object.assign(document.createElement('a'), {href: link.href, textContent: link.label});
  open.addEventListener('click', requestTouchVibration);
  box.append(why, open);
  const popover = openPopover({anchor, content: box, placement: 'auto', label: name + ' level', width: 300, onClose() {
    window.removeEventListener('hashchange', popover.close);
    anchor.focus({preventScroll: true});
  }});
  popover.element.setAttribute('aria-describedby', why.id);
  // The link is all there is to reach here, so Tab goes back to the picker.
  popover.element.addEventListener('keydown', (event) => { if (event.key === 'Tab') { event.preventDefault(); popover.close(); } });
  window.addEventListener('hashchange', popover.close);
  popoverStyle().done.then(() => open.focus({preventScroll: true}), () => {});
  return popover;
}

// The room an open list takes at the foot of the window, for the app's round chat button, which then
// stands above it (chat/widget/window.css); the tallest one counts, and 0 gives it back.
const rooms = new Map();
function keepRoom(owner, px) {
  if (px) rooms.set(owner, px); else rooms.delete(owner);
  document.documentElement.style.setProperty('--save-pill-room', Math.max(0, ...rooms.values()) + 'px');
}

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
  if (column) column.classList.add('save-pill-column'); else el.classList.add('is-inline');
  (column || host).append(el);

  let changes = [], blocked = [], busy = false, gone = false, armTimer = null, level = null, open = null, refusal = null, shown = 0;
  // A null `leavePrompt` (the Components page's specimen) skips the leaving guard.
  const stopGuard = leavePrompt ? guardLeaving(host, leavePrompt, () => changes.length > 0) : () => {};
  // The shell keeps a visited page mounted but hidden, and the pill goes with it.
  const seen = new ResizeObserver(() => {
    if (!host.isConnected) { api.destroy(); return; }
    const away = !host.getClientRects().length;
    if (away) { open?.popover.close(); refusal?.close(); }
    el.hidden = away;
  });
  seen.observe(host);
  // Its layout width, so the slide's scaling doesn't count.
  let saveWidth = 0, room = 0;
  const width = new ResizeObserver(([{borderBoxSize}]) => {
    saveWidth = borderBoxSize[0].inlineSize;
    slot.style.setProperty('--save-width', saveWidth + 'px'); tighten();
  });
  // On a closed sheet's line with no room for both, Save stands alone: the level is back once the sheet opens or
  // nothing waits. 46 is the level's padding, gap and caret there, 12 the margins around Save (save-pill.css).
  const tighten = () => el.classList.toggle('is-tight', room > 0 && changes.length > 0 && !!level && levelName.scrollWidth + 46 + saveWidth + 12 > room);
  width.observe(split);

  function toggle(button, content, options) {
    const same = open?.button === button;
    open?.popover.close();
    if (same) return;
    // Anchored to the whole pill, so a press on Save with the list open still saves.
    const popover = openPopover({anchor: el, content, placement: 'auto', className: 'save-pill-popover', ...options, onClose: () => {
      if (content.contains(document.activeElement)) button.focus({preventScroll: true});
      button.setAttribute('aria-expanded', 'false'); el.removeAttribute('aria-expanded');
      open = null; disarm(); roomFor();
      // News that came while the level picker was open waits for the press that chose a level,
      // then shows its list instead of taking the place of the picker and swallowing the press.
      if (button === levelButton && !gone) setTimeout(() => {
        if (!gone && !open && result.textContent && changes.length) showDetails();
      }, 0);
    }});
    el.removeAttribute('aria-expanded'); button.setAttribute('aria-expanded', 'true');
    open = {button, popover}; roomFor();
    if (content === details) details.focus({preventScroll: true});
  }
  // The round chat button stands above what is open, so it covers none of it.
  const roomFor = () => keepRoom(el, open ? open.popover.element.offsetHeight + el.offsetHeight + 28 : 0);
  const showDetails = () => { if (!open) toggle(more, details, {label: 'Unsaved changes', width: 360, align: 'end'}); };

  function openLevels() {
    const menu = make('div', 'popover-menu save-pill-levels');
    for (const {id, name, refusal: refuse} of level.levels) {
      const item = make('button', 'popover-item');
      item.append(make('span', '', name), make('span', 'popover-check', '✓')); item.lastChild.setAttribute('aria-hidden', 'true');
      item.setAttribute('role', 'menuitemradio'); item.setAttribute('aria-checked', String(id === level.value));
      item.classList.toggle('is-checked', id === level.value);
      if (refuse?.()) item.setAttribute('aria-disabled', 'true');
      press(item, () => {
        open?.popover.close();
        const why = refuse?.();
        if (why) refusal = explainLevel(levelButton, name, why);
        else if (id !== level.value) { level = {...level, value: id}; paint(); level.onChange?.(id); }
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
    el.classList.toggle('is-busy', busy); tighten();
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
    /** Lifts the pill over a sheet at the window's foot, or puts it back in the page. `beside` is the
     *  width it may take on the line of a closed sheet's heading; 0 floats it over the sheet. */
    raise(on, right = 0, beside = 0) {
      el.style.setProperty('--save-pill-right', right + 'px');
      el.style.setProperty('--save-pill-max', beside + 'px');
      room = on ? beside : 0;
      el.classList.toggle('is-beside', room > 0); tighten();
      if (gone || on === el.classList.contains('is-raised')) return;
      open?.popover.close();
      el.classList.toggle('is-raised', on);
      (on ? document.body : column || host).append(el);
    },
    /** How much of the window's foot the pill stands in, with a little air; 0 while it is away. */
    room() {
      if (el.hidden || el.classList.contains('is-away') || !el.offsetHeight) return 0;
      return Math.max(0, Math.round(window.innerHeight - el.getBoundingClientRect().top) + 8);
    },
    destroy() { gone = true; clearTimeout(armTimer); open?.popover.close(); refusal?.close(); seen.disconnect(); width.disconnect(); stopGuard(); keepRoom(el, 0); host.classList.remove('has-save-pill'); el.remove(); },
  };
  return api;
}
