'use strict';
// The popover of a lane chip: right-click, a long press on a touch screen, or the Menu key (Shift+F10) on a focused chip
// opens a small panel at the pointer with the session's details and the buttons of the card's Controls area, so the card
// itself need not be opened. A left click still opens the card. The panel is the shared Popover (components/popover); its
// content is the card's own: sessionPanel (task-links.js) and controlsArea (card-controls.js), fed by the page.
import {openPopover} from '../../../components/popover/popover.js';
import {sessionPanel} from './task-links.js';
import {controlsArea} from './card-controls.js';

/** How long a touch is held before the panel opens, and how far the finger may drift meanwhile (as session-menu does). */
export const HOLD_MS = 500;
export const SLOP_PX = 8;
/** A press this recent opened the panel: its release and the system's own menu are ignored. */
const AFTER_OPEN_MS = 700;
/** How far the chip may move before a scroll closes the panel. */
const MOVED_PX = 4;
/** After a redraw the page puts a sideways-scrolled strip back: a scroll this soon is the page's own. */
const REDRAW_MS = 300;

/** Whether a key press asks for the context menu: the Menu key, or Shift+F10. */
export const isMenuKey = event => event.key === 'ContextMenu' || (event.key === 'F10' && Boolean(event.shiftKey) && !event.ctrlKey && !event.altKey && !event.metaKey);
/** Whether a finger drifted too far from where it went down for a long press. */
export const drifted = (from, to) => Math.hypot(to.x - from.x, to.y - from.y) > SLOP_PX;
/** Whether a chip has moved far enough since the panel was placed that a scroll should close it. */
export const moved = (before, now) => Math.hypot(now.left - before.left, now.top - before.top) >= MOVED_PX;

const make = (tag, className, text = '') => Object.assign(document.createElement(tag), {className, textContent: text});

/** The panel's content. `target` is {name, session, members (of a merged build), actions, controls (false when the task has ended and no release is left to audit), disabled, loading};
    `state` is what is kept across redraws: {asking, reason, busy, message, failed}. */
export function menuBody({target, state, onAsk, onRun}) {
  const root = make('div', 'bq-menu');
  root.append(make('h4', 'bq-menu-title', target.name));
  if (target.session?.name) root.append(sessionPanel(target.session));
  else if (target.members?.length) for (const {task, session} of target.members) {
    root.append(make('h5', 'bq-menu-heading', task), session.name ? sessionPanel(session) : make('p', 'bq-menu-none', 'No session is recorded for this task.'));
  }
  else root.append(make('p', 'bq-menu-none', 'No session is recorded for this task.'));
  if (target.controls) {
    root.append(make('h5', 'bq-menu-heading', 'Controls'));
    const area = controlsArea({state, disabled: target.disabled, loading: target.loading, actions: target.actions, onAsk, onRun});
    if (state.message) {
      const note = make('p', 'tp-queue-note', state.message);
      note.setAttribute('role', 'status');
      if (state.failed) note.dataset.tone = 'danger';
      area.append(note);
    }
    root.append(area);
  }
  return root;
}

/** One chip popover for the page. `list` holds the chips; `resolve(id)` gives the target of a chip's job id, or null when it
    has none (the system's right-click menu then stays) or its build is gone; `run(id, action, reason, state)` does an
    action; `opened(id)` lets the page read more for the panel. */
export function createChipMenu({list, resolve, run, opened = () => {}}) {
  let current = null; // {id, state, popover, at}
  let heldOpen = 0; // when a long press opened it
  let timer = 0;
  let start = null;
  let due = false;
  const chipOf = id => list.querySelector('.qchip[data-job="' + CSS.escape(id) + '"]');
  const typing = () => Boolean(current && current.popover.element.contains(document.activeElement) && document.activeElement.matches('input, textarea, select'));
  const focusable = () => [...(current?.popover.element.querySelectorAll('button:not(:disabled), a[href]') || [])];

  function close(giveFocus = true) {
    if (!current) return;
    const {popover, id} = current;
    current = null;
    popover.close();
    if (giveFocus) chipOf(id)?.focus({preventScroll: true});
  }
  // Draws the body again from what the page knows now. A half-typed reason stays in `state`, typing is never interrupted,
  // and a chip whose build is gone closes the panel.
  function paint() {
    if (!current) return;
    const target = resolve(current.id);
    if (!target) { close(false); return; }
    if (typing()) { due = true; return; }
    due = false;
    // The control in use keeps the focus through the redraw: found again by its button key, else by its place in the panel.
    const focus = focusable().indexOf(document.activeElement), held = focus >= 0 ? document.activeElement.dataset.queue : null;
    const {state} = current;
    const body = menuBody({target, state, onRun: (action, reason) => {
      // A field in use would hold the redraw back: the panel must show "Working on it…" and the result at once. The typed reason is in `state`.
      document.activeElement?.blur?.();
      void run(current.id, action, reason, state);
    }, onAsk: action => {
      const before = state.asking;
      Object.assign(state, {asking: action?.id || null, reason: undefined, message: '', failed: false});
      paint();
      focusable().find(node => node.dataset.queue === (action ? 'no' : 'do-' + before))?.focus({preventScroll: true});
    }});
    current.popover.element.replaceChildren(body);
    if (focus >= 0) (focusable().find(node => held && node.dataset.queue === held) || focusable()[focus])?.focus({preventScroll: true});
    current.popover.place();
    const chip = chipOf(current.id);
    if (chip) current.at = chip.getBoundingClientRect();
    current.drawn = Date.now();
  }
  // A scroll that carries the chip away closes the panel; the page's own redraws put the chips back in place and do not.
  function scrolled(event) {
    if (!current || current.popover.element.contains(event.target)) return;
    const chip = chipOf(current.id);
    if (!chip || !moved(current.at, chip.getBoundingClientRect())) return;
    if (Date.now() - current.drawn < REDRAW_MS) current.at = chip.getBoundingClientRect(); else close();
  }
  function open(chip, point) {
    const id = chip.dataset.job;
    if (!resolve(id)) return false;
    close(false);
    const popover = openPopover({point, content: make('div'), label: 'Details and controls of ' + (chip.title || chip.textContent.trim()), width: 340,
      data: {source: 'chip-menu'}, onClose: () => {
        document.removeEventListener('scroll', scrolled, true);
        // Escape or a press outside: the panel shut itself, and the focus goes back to the chip.
        if (current?.popover === popover) { current = null; chipOf(id)?.focus({preventScroll: true}); }
      }});
    current = {id, state: {}, popover, at: chip.getBoundingClientRect()};
    popover.element.addEventListener('contextmenu', event => event.preventDefault());
    popover.element.addEventListener('focusout', () => setTimeout(() => { if (due && current) paint(); }, 600));
    document.addEventListener('scroll', scrolled, true);
    paint();
    // The panel is at the end of the page, so the keyboard's focus goes into it.
    // Until the shared panel's stylesheet has applied it is hidden, and a hidden panel cannot take the focus: try again shortly.
    const focusFirst = tries => {
      if (current?.popover !== popover || popover.element.contains(document.activeElement)) return;
      focusable()[0]?.focus({preventScroll: true});
      if (tries > 0 && !popover.element.contains(document.activeElement)) setTimeout(() => focusFirst(tries - 1), 50);
    };
    focusFirst(40);
    opened(id);
    return true;
  }

  function bind(signal) {
    const under = chip => { const rect = chip.getBoundingClientRect(); return {x: rect.left + Math.min(rect.width, 80) / 2, y: rect.bottom}; };
    list.addEventListener('contextmenu', event => {
      const chip = event.target.closest?.('.qchip');
      if (!chip || !resolve(chip.dataset.job)) return;
      event.preventDefault();
      event.stopPropagation();
      // A touch long press already opened it; the system's own contextmenu follows it.
      if (Date.now() - heldOpen < AFTER_OPEN_MS) return;
      // From the keyboard the event carries no pointer position: the panel opens under the chip.
      open(chip, event.clientX || event.clientY ? {x: event.clientX, y: event.clientY} : under(chip));
    }, {signal});
    list.addEventListener('keydown', event => {
      const chip = event.target.closest?.('.qchip');
      if (!chip || !isMenuKey(event) || !resolve(chip.dataset.job)) return;
      event.preventDefault();
      event.stopPropagation();
      open(chip, under(chip));
    }, {signal});
    const cancel = () => { clearTimeout(timer); timer = 0; start = null; };
    list.addEventListener('pointerdown', event => {
      if (event.pointerType === 'mouse' || event.button > 0) return;
      const chip = event.target.closest?.('.qchip');
      if (!chip || !resolve(chip.dataset.job)) return;
      const at = start = {x: event.clientX, y: event.clientY};
      heldOpen = 0;
      timer = setTimeout(() => { timer = 0; if (chip.isConnected && open(chip, at)) heldOpen = Date.now(); }, HOLD_MS);
    }, {signal, passive: true});
    list.addEventListener('pointermove', event => { if (start && drifted(start, {x: event.clientX, y: event.clientY})) cancel(); }, {signal, passive: true});
    for (const type of ['pointerup', 'pointercancel', 'pointerleave']) list.addEventListener(type, cancel, {signal, passive: true});
    // The release after a long press must not open the card under the finger.
    list.addEventListener('click', event => {
      if (Date.now() - heldOpen < AFTER_OPEN_MS && event.target.closest?.('.qchip')) { event.preventDefault(); event.stopPropagation(); }
    }, {signal, capture: true});
    signal?.addEventListener('abort', () => { cancel(); close(false); });
  }
  return {bind, paint, close, open, id: () => current?.id || null, isOpen: () => Boolean(current)};
}
