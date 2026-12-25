'use strict';
// The save shelf: a bar that slides up from the bottom of a page while it has unsaved changes.
// "N unsaved changes" opens the list of changes, each with its own undo; Reset drops them all
// (a second press confirms) and Save keeps them. Problems that block Save show above the bar.
// `setLevel` puts a member level picker in the bar, which then stays on screen without changes too.
// While there are changes, closing or reloading the tab and in-app links ask before leaving.
import { confirmDialog } from '../confirm-dialog/confirm-dialog.js';
import { requestTouchVibration } from '../vibrate/vibrate.js';

/** Asks `prompt` before leaving while `pending()` and `host` is on screen; stops itself once
 *  `host` is gone. The shell keeps a visited page mounted but hidden, and it asks nothing then. */
function guardLeaving(host, prompt, pending) {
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

// How tall the shelf on screen is, for the app's round chat button, which stands above it
// (chat/widget/window.css). A shelf on a hidden page measures 0, so the tallest one is the visible one.
const heights = new Map();
const publishRoom = () => document.documentElement.style.setProperty('--save-shelf-room', Math.max(0, ...heights.values()) + 'px');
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
  const reset = document.createElement('button'); reset.type = 'button'; reset.className = 'ac-btn ac-btn-ghost save-shelf-btn save-shelf-reset'; reset.textContent = 'Reset';
  const save = document.createElement('button'); save.type = 'button'; save.className = 'ac-btn ac-btn-primary save-shelf-btn'; save.textContent = 'Save';
  const levelBox = document.createElement('label'); levelBox.className = 'save-shelf-level'; levelBox.hidden = true;
  const levelSelect = document.createElement('select'); levelSelect.className = 'ac-input';
  levelBox.append(Object.assign(document.createElement('span'), {textContent: 'Level'}), levelSelect);
  let onLevel = null;
  levelSelect.addEventListener('change', () => onLevel?.(levelSelect.value));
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
    /** `{levels: [{id, name}], value, label, onChange}` shows the picker; null takes it away. */
    setLevel(next) {
      onLevel = next ? next.onChange : null;
      levelBox.hidden = !next;
      if (next) {
        levelSelect.setAttribute('aria-label', next.label || 'Member level to edit');
        levelSelect.replaceChildren(...next.levels.map((level) => Object.assign(document.createElement('option'), {value: level.id, textContent: level.name})));
        levelSelect.value = next.value;
      }
      paint();
    },
    destroy() { clearTimeout(armTimer); clearTimeout(leaveTimer); stopGuard(); room.unobserve(el); heights.delete(el); publishRoom(); el.remove(); },
  };
}
