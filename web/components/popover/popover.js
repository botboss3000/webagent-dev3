// Popover: a floating panel anchored to a trigger, the pattern Radix, MUI and Headless UI all
// call a Popover. It owns what every anchored panel needs: placement above or below the anchor
// kept inside the viewport, light dismiss (an outside press or Escape), the trigger's
// aria-expanded, and a blur-and-rise enter/exit. Content is whatever the caller supplies.
//
//   const popover = openPopover({ anchor, content, label: 'Mode', role: 'listbox', onClose });
//   popover.close();

import './popover-style.js';

let current = null;

/** Opens a popover on `anchor` (a button). Any popover already open closes first. */
export function openPopover({ anchor, content, label = '', role = 'dialog', placement = 'above', width = 272, onClose = () => {} }) {
  current?.close();
  const element = document.createElement('div');
  element.className = 'popover';
  element.dataset.placement = placement;
  element.setAttribute('role', role);
  if (label) element.setAttribute('aria-label', label);
  element.style.width = `min(${width}px, calc(100vw - 24px))`;
  element.append(content);
  // Pressing inside the panel must not pull focus from the field it was opened beside (a phone's keyboard stays up).
  element.addEventListener('mousedown', (event) => event.preventDefault());
  document.body.append(element);

  const rect = anchor.getBoundingClientRect();
  element.style.left = `${Math.max(12, Math.min(rect.left, window.innerWidth - element.offsetWidth - 12))}px`;
  if (placement === 'below') element.style.top = `${rect.bottom + 12}px`;
  else element.style.bottom = `${window.innerHeight - rect.top + 12}px`;
  element.style.transformOrigin = `${placement === 'below' ? 'top' : 'bottom'} left`;
  anchor.setAttribute('aria-expanded', 'true');

  const outside = (event) => { if (!element.contains(event.target) && !anchor.contains(event.target)) popover.close(); };
  const keys = (event) => { if (event.key === 'Escape') { event.stopPropagation(); popover.close(); } };
  document.addEventListener('pointerdown', outside, true);
  document.addEventListener('keydown', keys, true);
  requestAnimationFrame(() => element.classList.add('is-open'));

  const popover = {
    element,
    close() {
      if (current !== popover) return;
      current = null;
      element.classList.remove('is-open');
      anchor.setAttribute('aria-expanded', 'false');
      document.removeEventListener('pointerdown', outside, true);
      document.removeEventListener('keydown', keys, true);
      setTimeout(() => element.remove(), 300);
      onClose();
    },
  };
  current = popover;
  return popover;
}
