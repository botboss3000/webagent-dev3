'use strict';
// The save shelf: a bar that slides up from the bottom of a page while it has unsaved changes.
// "N unsaved changes" opens the list of changes, each with its own undo; Reset drops them all
// (a second press confirms) and Save keeps them. Problems that block Save show above the bar.
// `setLevel` puts a member level picker in the bar, which then stays on screen without changes too;
// a level that cannot be edited now is greyed there, and pressing it says why.
// While there are changes, closing or reloading the tab and in-app links ask before leaving.
import { createSelect } from '../config-controls/config-controls.js';
import { confirmDialog } from '../confirm-dialog/confirm-dialog.js';
import { openPopover } from '../popover/popover.js';
import { popoverStyle } from '../popover/popover-style.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';

/** Asks `prompt` before leaving while `pending()` and `host` is on screen; stops itself once
 *  `host` is gone. The shell keeps a visited page mounted but hidden, and it asks nothing then. */
export function guardLeaving(host, prompt, pending) {
  const asks = () => pending() && !host.closest('[hidden]');
  const onUnload = (event) => { if (!host.isConnected) { stop(); return; } if (asks()) { event.preventDefault(); event.returnValue = ''; } };
  let approved = false;
  const onClick = async (event) => {
    if (approved) return;
    if (!host.isConnected) { stop(); return; }
    const target = event.target.closest?.('a[href^="#"],[data-href]');
    if (!target || !asks()) return;
    const next = target.getAttribute('href') || target.dataset.href || '';
    if (next === location.hash) return;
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
export function explainLevel(anchor, name, { text, link }) {
  const box = document.createElement('div'); box.className = 'save-shelf-refusal';
  const why = Object.assign(document.createElement('p'), {id: 'save-shelf-refusal-text', textContent: text});
  const open = Object.assign(document.createElement('a'), {href: link.href, textContent: link.label});
  open.addEventListener('click', requestTouchVibration);
  box.append(why, open);
  const popover = openPopover({anchor, content: box, label: name + ' level', width: 300, onClose() {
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

// How tall the shelf on screen is, for the app's round chat button, which stands above it
// (chat/widget/window.css). A shelf on a hidden page measures 0, so the tallest one is the visible one.
const heights = new Map();
const publishRoom = () => document.documentElement.style.setProperty('--save-shelf-room', Math.max(0, ...heights.values()) + 'px');
/** Keeps `px` free under the round chat button for `owner` (../save-pill); 0 gives it back. */
export function keepRoom(owner, px) { if (px) heights.set(owner, px); else heights.delete(owner); publishRoom(); }
const room = new ResizeObserver((entries) => {
  for (const {target} of entries) { if (target.isConnected) heights.set(target, target.offsetHeight); else heights.delete(target); }
  publishRoom();
});

/** Mounts the shelf at the end of `host`. `onSave` and `onReset` return promises. */
export function mountSaveShelf(host, {onSave, onReset, leavePrompt = 'This page has unsaved changes. Leave it?'}) {
  const el = document.createElement('section');
  el.className = 'save-shelf'; el.hidden = true;
  el.setAttribute('aria-label', 'Unsaved changes');
  const list = document.createElement('ul'); list.className = 'save-shelf-list'; list.hidden = true;
  const problems = document.createElement('ul'); problems.className = 'save-shelf-problems'; problems.hidden = true;
  const result = document.createElement('p'); result.className = 'save-shelf-result'; result.setAttribute('role', 'status');
  const bar = document.createElement('div'); bar.className = 'save-shelf-bar';
  const count = document.createElement('button'); count.type = 'button'; count.className = 'save-shelf-count';
  count.setAttribute('aria-expanded', 'false');
  const reset = document.createElement('button'); reset.type = 'button'; reset.className = 'btn save-shelf-btn save-shelf-reset'; reset.textContent = 'Reset';
  const save = document.createElement('button'); save.type = 'button'; save.className = 'btn btn-primary save-shelf-btn'; save.textContent = 'Save';
  const levelBox = document.createElement('label'); levelBox.className = 'save-shelf-level'; levelBox.hidden = true;
  let levels = [], refusal = null;
  const levelSelect = createSelect({label: 'Member level to edit', small: false, onChange: (id) => onLevel?.(id), onRefused(id) {
    const level = levels.find((one) => one.id === id), why = level?.refusal?.();
    if (why) refusal = explainLevel(levelSelect, level.name, why);
  }}).input;
  // Greys the levels that cannot be edited now; asked again whenever the picker is used.
  const greyLevels = () => { for (const option of levelSelect.options) option.disabled = Boolean(levels.find((level) => level.id === option.value)?.refusal?.()); };
  levelSelect.addEventListener('focus', greyLevels);
  for (const press of ['mousedown', 'touchstart']) levelSelect.addEventListener(press, () => refusal?.close(), {passive: true});
  levelBox.append(Object.assign(document.createElement('span'), {textContent: 'Level'}), levelSelect);
  let onLevel = null;
  bar.append(levelBox, count, reset, save);
  el.append(list, problems, result, bar);
  host.append(el);
  room.observe(el);
  let changes = [], blocked = [], busy = false, armTimer = null;
  // A null `leavePrompt` (the gallery specimen) skips the leaving guard.
  const stopGuard = leavePrompt ? guardLeaving(host, leavePrompt, () => changes.length > 0) : () => {};

  const disarm = () => { clearTimeout(armTimer); delete reset.dataset.armed; reset.textContent = 'Reset'; reset.classList.remove('warning'); };
  const open = (next) => { list.hidden = !next; count.setAttribute('aria-expanded', String(next)); };

  let leaveTimer = null;
  // Slides down out of view, then hides; reduced motion hides at once.
  function leave() {
    if (el.hidden || el.classList.contains('is-leaving')) return;
    el.classList.remove('is-entering'); el.classList.add('is-leaving');
    const done = () => { clearTimeout(leaveTimer); el.classList.remove('is-leaving'); if (!changes.length && !onLevel) el.hidden = true; };
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) { done(); return; }
    el.addEventListener('animationend', done, {once: true});
    leaveTimer = setTimeout(done, 300);
  }

  function paint() {
    const idle = !changes.length;
    for (const element of [count, reset, save]) element.hidden = idle;
    if (idle) { disarm(); open(false); result.textContent = ''; problems.hidden = true; if (!onLevel) { leave(); return; } }
    const wasHidden = el.hidden || el.classList.contains('is-leaving');
    clearTimeout(leaveTimer); el.classList.remove('is-leaving'); el.hidden = false;
    if (wasHidden) { el.classList.remove('is-entering'); void el.offsetWidth; el.classList.add('is-entering'); }
    if (idle) return;
    count.textContent = changes.length === 1 ? '1 unsaved change' : changes.length + ' unsaved changes';
    list.replaceChildren(...changes.map((change) => {
      const item = document.createElement('li');
      const label = document.createElement('span'); label.textContent = change.label;
      const undo = document.createElement('button'); undo.type = 'button'; undo.className = 'save-shelf-undo';
      undo.textContent = '×'; undo.title = 'Undo this change'; undo.setAttribute('aria-label', 'Undo: ' + change.label);
      undo.disabled = busy;
      undo.addEventListener('click', (event) => { requestTouchVibration(event); act(change.undo); });
      item.append(label, undo);
      return item;
    }));
    problems.replaceChildren(...blocked.map((message) => { const item = document.createElement('li'); item.textContent = message; return item; }));
    problems.hidden = !blocked.length;
    save.disabled = busy || blocked.length > 0;
    reset.disabled = busy;
    count.disabled = busy;
  }

  async function act(work) {
    if (busy) return;
    busy = true; result.textContent = ''; paint();
    try { await work(); }
    catch (error) { result.textContent = error.message || 'Request failed'; }
    finally { busy = false; paint(); }
  }

  count.addEventListener('click', (event) => { requestTouchVibration(event); open(list.hidden); });
  save.addEventListener('click', (event) => { requestTouchVibration(event); disarm(); act(onSave); });
  reset.addEventListener('click', (event) => {
    requestTouchVibration(event);
    if (!reset.dataset.armed) {
      reset.dataset.armed = '1'; reset.textContent = 'Confirm reset'; reset.classList.add('warning');
      armTimer = setTimeout(disarm, 4000);
      return;
    }
    disarm();
    act(onReset);
  });

  return {
    /** `changes`: [{label, undo}]; `problems`: messages that block Save; `result`: how the last Save ended. */
    set(next) { changes = next.changes || []; blocked = next.problems || []; if (next.result !== undefined) result.textContent = next.result; paint(); },
    /** `{levels: [{id, name, refusal}], value, label, onChange}` shows the picker; null takes it away.
     *  `refusal()` answers `{text, link: {label, href}}` while that level cannot be edited, else null. */
    setLevel(next) {
      onLevel = next ? next.onChange : null;
      levelBox.hidden = !next;
      if (next) {
        levels = next.levels;
        levelSelect.setAttribute('aria-label', next.label || 'Member level to edit');
        levelSelect.replaceChildren(...next.levels.map((level) => Object.assign(document.createElement('option'), {value: level.id, textContent: level.name})));
        levelSelect.value = next.value;
        greyLevels();
      }
      paint();
    },
    destroy() { refusal?.close(); clearTimeout(armTimer); clearTimeout(leaveTimer); stopGuard(); room.unobserve(el); heights.delete(el); publishRoom(); el.remove(); },
  };
}
