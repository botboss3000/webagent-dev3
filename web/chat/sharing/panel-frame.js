// The frame of the Share, Request help and People panels: a shelf from the right (the whole width on a phone) with
// a heading and Close. Escape, the phone's back press, the backdrop and the button that opened it
// close it, and focus goes back to that button.

import { createShelf } from '../../components/shelf/shelf.js';
import { icon } from '../../components/icon/icon.js';
import { backAnswered, pushBackHandler } from '../../shell/history-back.js';

const SHEET = new URL('./sharing.css', import.meta.url).href;

/** An element with a class and plain text; names and messages only ever get in this way. */
export function node(tag, className = '', text = '') {
  const element = document.createElement(tag);
  if (className) element.className = className;
  if (text) element.textContent = text;
  return element;
}

/** A button in the app's look. */
export function button(label, onPress, className = 'btn') {
  const element = node('button', className, label);
  element.type = 'button';
  element.addEventListener('click', onPress);
  return element;
}

/** A day and time as "27 Dec, 14:30", from seconds. */
export const dayTime = (seconds) => new Date(seconds * 1000)
  .toLocaleString('en-GB', { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit', hour12: false });

/** Loads the panels' styles once per page. */
export function addSharingStyles() {
  if (!document.querySelector(`link[href="${SHEET}"]`)) document.head.append(Object.assign(document.createElement('link'), { rel: 'stylesheet', href: SHEET }));
}

/**
 * Opens a panel for the chat `surface` belongs to. `fill(body, close)` draws it and returns a
 * function for when it closes. Returns `{ close }`.
 */
export function openPanel({ surface, trigger, title, fill, onClose }) {
  addSharingStyles();
  const panel = node('aside', 'chat-shelf chat-people-panel');
  panel.setAttribute('role', 'dialog');
  panel.setAttribute('aria-label', title);
  const backdrop = node('div', 'chat-shelf-backdrop');
  const head = node('div', 'chat-shelf-head');
  const shut = button('', () => close(), 'chat-shelf-btn');
  shut.title = 'Close';
  shut.setAttribute('aria-label', 'Close');
  shut.innerHTML = icon('close', 18);
  head.append(node('h2', 'chat-shelf-title', title), shut);
  const body = node('div', 'chat-people-body');
  panel.append(head, body);
  // The corner chat's window keeps the panel inside the window; elsewhere it opens inside the card.
  const container = surface.dataset.chatLockAgent ? surface : surface.querySelector(':scope > .chat-surface') || surface;
  const shelf = createShelf({ side: 'right', panel, backdrop, container, swipe: { close: () => close() } });
  let open = true;
  let emptied = null;
  let releaseBack = null;
  function close() {
    if (!open) return;
    open = false;
    const back = releaseBack;
    releaseBack = null;
    back?.();
    document.removeEventListener('keydown', onKey);
    trigger.setAttribute('aria-expanded', 'false');
    emptied?.();
    shelf.close();
    trigger.focus();
    onClose();
  }
  const onKey = (event) => { if (event.key === 'Escape' && !event.defaultPrevented) close(); };
  document.addEventListener('keydown', onKey);
  backdrop.addEventListener('click', close);
  if (backAnswered()) releaseBack = pushBackHandler(() => { releaseBack = null; close(); return true; });
  trigger.setAttribute('aria-expanded', 'true');
  shelf.open(container);
  shut.focus({ preventScroll: true });
  emptied = fill(body, close);
  if (!open) emptied?.();
  return { close };
}
