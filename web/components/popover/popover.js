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
// placement: 'above' (default), 'below', or 'auto' (the side of the anchor that holds it, else the roomier
// one, no taller than the room there); with a point it opens at the pointer.
// closeOnScroll: closes once a scroll has moved its anchor (or what is under the point), unless a field
// inside is being typed in. A scroll elsewhere, such as a chat following a new message, leaves it open.
// A menu's rows are the `popover-menu` markup listed in popover.css; never draw rows of your own.
// width: px cap, or null to size to the content. Returns { element, place, close };
// call place() after changing the content's size.

import { popoverStyle } from './popover-style.js';
import { wearLook } from '../appearance/panel-look.js';

let current = null;

export function openPopover({ anchor = null, point = null, from = null, content, label = '', role = 'dialog', placement = 'above', width = 272, align = 'start', className = '', data = {}, closeOnScroll = false, onClose = () => {} }) {
  current?.close();
  const element = document.createElement('div');
  element.className = `popover ${className}`.trim();
  let mode = point ? 'point' : placement;
  element.dataset.placement = mode === 'auto' ? 'below' : mode;
  Object.assign(element.dataset, data);
  element.setAttribute('role', role);
  if (label) element.setAttribute('aria-label', label);
  element.style.width = width ? `min(${width}px, calc(100vw - 24px))` : 'max-content';
  element.style.maxWidth = 'calc(100vw - 24px)';
  element.style.maxHeight = 'min(80vh, 640px)';
  element.style.overflowY = 'auto';
  element.append(content);
  // Pressing inside the panel must not pull focus from the field it was opened beside (a phone's keyboard
  // stays up); a field inside the panel takes the press as any field does.
  element.addEventListener('mousedown', (event) => { if (!event.target.closest('input, textarea, select, [contenteditable]')) event.preventDefault(); });
  // A menu at the pointer keeps to the element it was opened over: an embedded widget grows its
  // frame for the panel (web/embed/embed-app.js) and the chat moves inside it.
  const under = point ? document.elementFromPoint(point.x, point.y) : null;
  const opened = under?.getBoundingClientRect();
  const held = anchor || under;
  let placedAt = null;   // where `held` was when the panel was last placed
  wearLook(element, from || anchor || under, 'popup');
  document.body.append(element);

  // Layout size, not the rendered box: the closed state is scaled to 96%, which would place a
  // full-size panel past the viewport edge once it opens.
  const clamp = (value, size, limit) => Math.max(12, Math.min(value, limit - size - 12));
  // Positions the panel beside its anchor (or point) for the current viewport.
  const place = () => {
  placedAt = held?.getBoundingClientRect();
  if (placement === 'auto' && !point) {
    const rect = anchor.getBoundingClientRect();
    const under = window.innerHeight - rect.bottom - 24, over = rect.top - 24;
    element.style.maxHeight = 'min(80vh, 640px)';
    mode = element.offsetHeight <= under || under >= over ? 'below' : 'above';
    element.dataset.placement = mode;
    element.style.maxHeight = `min(80vh, 640px, ${Math.max(mode === 'below' ? under : over, 160)}px)`;
    element.style[mode === 'below' ? 'bottom' : 'top'] = 'auto';
  }
  const box = { width: element.offsetWidth, height: element.offsetHeight };
  if (mode === 'point') {
    const now = under?.isConnected ? under.getBoundingClientRect() : opened;
    const x = point.x + (now ? now.left - opened.left : 0), y = point.y + (now ? now.top - opened.top : 0);
    element.style.left = `${clamp(x, box.width, window.innerWidth)}px`;
    // Above a phone's keyboard, which covers the window's lower part without resizing it.
    const view = window.visualViewport;
    element.style.top = `${clamp(y, box.height, view ? Math.min(window.innerHeight, view.offsetTop + view.height) : window.innerHeight)}px`;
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
    // to a control inside the panel, so the panel stays open. So does a press in a menu placed over the panel.
    if (event.target.closest?.('.ctl-select-panel, [data-over-popover]')) return;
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
  const scrolled = (event) => {
    const active = document.activeElement;
    if (held?.isConnected) {
      const now = held.getBoundingClientRect();
      if (!event.target.contains(held) || Math.hypot(now.left - placedAt.left, now.top - placedAt.top) < 4) return;
    }
    if (element.contains(event.target) || event.target.closest?.('.ctl-select-panel') || (active?.matches?.('input, textarea') && element.contains(active))) return;
    popover.close();
  };
  if (closeOnScroll) document.addEventListener('scroll', scrolled, true);
  window.visualViewport?.addEventListener('resize', replace);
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
      // While it fades it can no longer be pressed, focused or read out.
      element.inert = true;
      element.setAttribute('aria-hidden', 'true');
      anchor?.setAttribute('aria-expanded', 'false');
      document.removeEventListener('pointerdown', outside, true);
      document.removeEventListener('keydown', keys, true);
      window.removeEventListener('resize', resize);
      document.removeEventListener('scroll', scrolled, true);
      window.visualViewport?.removeEventListener('resize', replace);
      setTimeout(() => element.remove(), 300);
      onClose();
    },
  };
  current = popover;
  return popover;
}
