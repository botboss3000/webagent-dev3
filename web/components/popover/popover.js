// Popover: a floating panel anchored to a trigger, the pattern Radix, MUI and Headless UI all
// call a Popover. It owns what every anchored panel needs: placement kept inside the viewport,
// light dismiss (an outside press, which only closes it; Escape or a resize), the trigger's aria-expanded, and a
// blur-and-rise enter/exit. Content is whatever the caller supplies.
//
//   openPopover({ anchor, content, label, role, placement, width, onClose })
//   openPopover({ point: { x, y }, content })      // a context menu at the pointer
//
// It takes the look of the anchor, or of what is under the point: a chat's from inside a chat, else the
// app's. `from` names another element to take it from (appearance/panel-look.js).
//
// placement: 'above' (default) or 'below' the anchor; with a point it opens at the pointer.
// width: px cap, or null to size to the content. Returns { element, place, close };
// call place() after changing the content's size.

import { popoverStyle } from './popover-style.js';
import { wearLook } from '../appearance/panel-look.js';

let current = null;

export function openPopover({ anchor = null, point = null, from = null, content, label = '', role = 'dialog', placement = 'above', width = 272, align = 'start', className = '', data = {}, onClose = () => {} }) {
  current?.close();
  const element = document.createElement('div');
  element.className = `popover ${className}`.trim();
  const mode = point ? 'point' : placement;
  element.dataset.placement = mode;
  Object.assign(element.dataset, data);
  element.setAttribute('role', role);
  if (label) element.setAttribute('aria-label', label);
  element.style.width = width ? `min(${width}px, calc(100vw - 24px))` : 'max-content';
  element.style.maxWidth = 'calc(100vw - 24px)';
  element.style.maxHeight = 'min(80vh, 640px)';
  element.style.overflowY = 'auto';
  element.append(content);
  // Pressing inside the panel must not pull focus from the field it was opened beside (a phone's keyboard stays up).
  element.addEventListener('mousedown', (event) => event.preventDefault());
  // A menu at the pointer keeps to the element it was opened over: an embedded widget grows its
  // frame for the panel (web/embed/embed-app.js) and the chat moves inside it.
  const under = point ? document.elementFromPoint(point.x, point.y) : null;
  const opened = under?.getBoundingClientRect();
  wearLook(element, from || anchor || under, 'popup');
  document.body.append(element);

  // Layout size, not the rendered box: the closed state is scaled to 96%, which would place a
  // full-size panel past the viewport edge once it opens.
  const clamp = (value, size, limit) => Math.max(12, Math.min(value, limit - size - 12));
  // Positions the panel beside its anchor (or point) for the current viewport.
  const place = () => {
  const box = { width: element.offsetWidth, height: element.offsetHeight };
  if (mode === 'point') {
    const now = under?.isConnected ? under.getBoundingClientRect() : opened;
    const x = point.x + (now ? now.left - opened.left : 0), y = point.y + (now ? now.top - opened.top : 0);
    element.style.left = `${clamp(x, box.width, window.innerWidth)}px`;
    element.style.top = `${clamp(y, box.height, window.innerHeight)}px`;
    element.style.transformOrigin = 'top left';
  } else {
    const rect = anchor.getBoundingClientRect();
    const left = align === 'end' ? rect.right - box.width : rect.left;
    element.style.left = `${clamp(left, box.width, window.innerWidth)}px`;
    if (mode === 'below') element.style.top = `${rect.bottom + 12}px`;
    else element.style.bottom = `${window.innerHeight - rect.top + 12}px`;
    element.style.transformOrigin = `${mode === 'below' ? 'top' : 'bottom'} ${align === 'end' ? 'right' : 'left'}`;
  }
  };
  place();
  // Unseen until its own stylesheet applies (normally long before the first panel opens).
  const style = popoverStyle();
  if (!style.ready) {
    element.style.visibility = 'hidden';
    style.done.then(() => { element.style.visibility = ''; replace(); }, () => popover.close());
  }
  if (mode !== 'point') anchor.setAttribute('aria-expanded', 'true');

  // Positions the open panel again, unless its anchor has left the page.
  const replace = () => { if (mode === 'point' || anchor.isConnected) place(); };

  // An outside press only closes the panel: it does not also focus, press or click what is under
  // it. Cancelling the press stops a mouse's focus and buttons; the click a touch still ends in is
  // swallowed when it comes (a drag or scroll ends in none, so the guard lapses).
  const swallow = (event) => { event.preventDefault(); event.stopPropagation(); };
  const outside = (event) => {
    if (element.contains(event.target) || anchor?.contains(event.target)) return;
    // A dropdown's list (config-controls createSelect) floats on the body: a press in it belongs
    // to a control inside the panel, so the panel stays open.
    if (event.target.closest?.('.ctl-select-panel')) return;
    if (event.button === 0) {
      event.preventDefault();
      document.addEventListener('click', swallow, { capture: true, once: true });
      setTimeout(() => document.removeEventListener('click', swallow, true), 800);
    }
    popover.close();
  };
  // Escape with a dropdown's list open closes only that list.
  const keys = (event) => { if (event.key === 'Escape' && !document.querySelector('.ctl-select-panel')) { event.stopPropagation(); popover.close(); } };
  // A phone's keyboard opening or closing changes only the height: the panel follows its anchor
  // instead of closing. A width change (rotation, window resize) still closes it.
  let openWidth = window.innerWidth;
  const resize = () => {
    // An embedded widget growing its frame for this panel (web/embed/embed-app.js) keeps it open.
    if (window.innerWidth !== openWidth && !document.body.dataset.frameResizing) { openWidth = window.innerWidth; popover.close(); return; }
    openWidth = window.innerWidth;
    replace();
  };
  document.addEventListener('pointerdown', outside, true);
  document.addEventListener('keydown', keys, true);
  window.addEventListener('resize', resize);
  requestAnimationFrame(() => element.classList.add('is-open'));

  const popover = {
    element,
    place: replace,
    close() {
      if (current !== popover) return;
      current = null;
      element.classList.remove('is-open');
      anchor?.setAttribute('aria-expanded', 'false');
      document.removeEventListener('pointerdown', outside, true);
      document.removeEventListener('keydown', keys, true);
      window.removeEventListener('resize', resize);
      setTimeout(() => element.remove(), 300);
      onClose();
    },
  };
  current = popover;
  return popover;
}
