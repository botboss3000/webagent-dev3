// Shared slide-in shelf: one panel and its backdrop sliding in from a screen edge inside a
// container (the page, or the card currently on stage), inheriting that container's clip.
// Left, right and bottom are implemented; top can be added through `side` and shelf.css.
// A bottom shelf (a sheet rising from the lower edge) is dragged down to close by its `grip`. Its look
// (fill, round top, shadow, no border) and its handle (`.shelf-grip`) are shelf.css's own.

import { addDrawer } from '../drawer-swipe/drawer-swipe.js';
import { installMotion } from '../motion/motion.js';
import { band, springTransition } from '../rubber-band/rubber-band.js';

const SIDES = new Set(['left', 'right', 'bottom']);
// A bottom shelf dragged down past this share of its height, or flicked down faster than
// FLICK_PX_MS, closes on release; otherwise it springs back.
const DRAG_CLOSE_SHARE = 0.3;
const FLICK_PX_MS = 0.5;
// Movement (px) before a press on the grip counts as a drag rather than a tap.
const DRAG_LOCK_PX = 6;

/**
 * Wraps `panel` (and optional `backdrop`) in the shared shelf behaviour. `side` is the edge the
 * panel comes in from (left, right or bottom). `container`, when set in `open(container)`, is the box it
 * opens inside. `home` gives a persistent shelf's resting place (`{ panel: { parent, next },
 * backdrop: { parent, next } }`): it returns there after closing; without `home` the panel and
 * backdrop are removed after sliding out. `swipe`, when given, registers the shelf with the
 * phone edge-swipe helper using the supplied open/close/enabled callbacks (left, right, and bottom:
 * a swipe up from the lower edge opens a bottom shelf; its grip closes it).
 * `grip`, for a bottom shelf, is the element (its handle bar, or the whole head) that drags the
 * shelf down to close it; `onDragClose` replaces the plain close for that gesture.
 * Returns `{ open(container), close({ after, immediate }), destroy(), isOpen() }`.
 */
export function createShelf({ side = 'right', panel, backdrop = null, container = null, home = null, swipe = null, grip = null, onDragClose = null }) {
  if (!SIDES.has(side)) throw new Error(`Shelf side "${side}" is not supported yet`);
  void installMotion();
  const persistent = Boolean(home);
  let open = false;
  let closePending = null;
  let placedIn = null;
  let removeDrawer = null;

  // Persistent shelves (the sidebar) keep their resting layout until they open; ephemeral
  // shelves are marked as soon as they are created.
  if (!persistent) mark(true);

  function mark(active) {
    panel.classList.toggle('shelf', active);
    if (active) panel.dataset.shelfSide = side;
    else delete panel.dataset.shelfSide;
    if (backdrop) backdrop.classList.toggle('shelf-backdrop', active);
  }

  function place(target) {
    const host = target || document.body;
    const contained = Boolean(target) && target !== document.body;
    if (backdrop && backdrop.parentNode !== host) host.append(backdrop);
    if (panel.parentNode !== host) host.append(panel);
    panel.classList.toggle('is-contained', contained);
    backdrop?.classList.toggle('is-contained', contained);
    placedIn = host;
  }

  function returnHome() {
    if (!persistent) {
      backdrop?.remove();
      panel.remove();
      return;
    }
    for (const [node, slot] of [[panel, home.panel], [backdrop, home.backdrop]]) {
      if (!node || !slot?.parent) continue;
      const next = slot.next?.parentNode === slot.parent ? slot.next : null;
      if (node.parentNode !== slot.parent || node.nextSibling !== next) slot.parent.insertBefore(node, next);
    }
  }

  function cancelClose() {
    if (!closePending) return;
    closePending.cancel();
    closePending = null;
  }

  function openShelf(target = container) {
    if (closePending) {
      // Reopened mid-close: keep sliding from where it is instead of finishing the close.
      cancelClose();
      panel.classList.remove('is-closing');
      backdrop?.classList.remove('is-closing');
      if (!open) {
        panel.classList.add('is-open');
        backdrop?.classList.add('is-open');
        open = true;
      }
    }
    const host = target || document.body;
    if (open) {
      if (placedIn !== host) place(target);
      registerSwipe();
      return;
    }
    // Mark, place and let the browser compute the closed position before opening, so moving the
    // panel into a new container cannot skip the transform transition.
    mark(true);
    panel.classList.remove('is-closing', 'is-open');
    backdrop?.classList.remove('is-closing', 'is-open');
    place(target);
    // That first position is taken with transitions off: a persistent panel just marked, or one
    // hidden until now, would otherwise start sliding toward closed and the open would jump.
    const held = [panel, backdrop].filter(Boolean).map((node) => [node, node.style.transition]);
    for (const [node] of held) node.style.transition = 'none';
    panel.getBoundingClientRect();
    backdrop?.getBoundingClientRect();
    for (const [node, value] of held) node.style.transition = value;
    panel.classList.add('is-open');
    backdrop?.classList.add('is-open');
    open = true;
    registerSwipe();
  }

  function closeShelf({ after = null, immediate = false } = {}) {
    if (closePending) return;
    if (!open) {
      if (!persistent) return;
      panel.classList.remove('is-open', 'is-closing');
      backdrop?.classList.remove('is-open', 'is-closing');
      return;
    }
    open = false;
    if (!persistent) dropSwipe();
    panel.classList.remove('is-open');
    backdrop?.classList.remove('is-open');
    panel.classList.add('is-closing');
    backdrop?.classList.add('is-closing');
    let finished = false;
    let timer = 0;
    const onEnd = (event) => {
      if (event.target === panel && event.propertyName === 'transform') finish();
    };
    const finish = () => {
      if (finished) return;
      finished = true;
      clearTimeout(timer);
      panel.removeEventListener('transitionend', onEnd);
      if (closePending === pending) closePending = null;
      panel.classList.remove('is-closing');
      backdrop?.classList.remove('is-closing');
      if (persistent) {
        returnHome();
        mark(false);
        panel.classList.remove('is-contained');
        backdrop?.classList.remove('is-contained');
      } else {
        backdrop?.remove();
        panel.remove();
      }
      placedIn = null;
      after?.();
    };
    const pending = {
      cancel() {
        finished = true;
        clearTimeout(timer);
        panel.removeEventListener('transitionend', onEnd);
      },
    };
    closePending = pending;
    const seconds = immediate ? 0 : parseFloat(getComputedStyle(panel).transitionDuration) || 0;
    if (!seconds) {
      finish();
      return;
    }
    panel.addEventListener('transitionend', onEnd);
    // A hidden tab may never end the transition, so a timer removes or restores the shelf anyway.
    timer = setTimeout(finish, seconds * 1000 + 100);
  }

  function dropSwipe() {
    removeDrawer?.();
    removeDrawer = null;
    dropGrip?.();
    dropGrip = null;
  }

  function destroy() {
    cancelClose();
    dropSwipe();
    panel.classList.remove('is-open', 'is-closing');
    backdrop?.classList.remove('is-open', 'is-closing');
    if (persistent) {
      returnHome();
      mark(false);
      panel.classList.remove('is-contained');
      backdrop?.classList.remove('is-contained');
    } else {
      backdrop?.remove();
      panel.remove();
    }
    placedIn = null;
    open = false;
  }

  // A bottom shelf follows a finger (or mouse) dragging its grip down, stretching on the shared
  // rubber band when pulled up past fully open, and settles open or closed on release.
  let dropGrip = null;
  if (grip && side === 'bottom') {
    let start = null;
    const moveTo = (dy) => {
      const at = dy < 0 ? band(dy, 'overswipe') : dy;
      panel.style.transform = `translateY(${at}px)`;
      if (backdrop) backdrop.style.opacity = String(Math.max(0, 1 - Math.max(0, dy) / Math.max(1, panel.offsetHeight)));
    };
    const reset = (spring) => {
      panel.style.transition = spring ? springTransition() : '';
      panel.style.transform = '';
      if (backdrop) { backdrop.style.transition = ''; backdrop.style.opacity = ''; }
      if (spring) setTimeout(() => { panel.style.transition = ''; }, 400);
    };
    const down = (event) => {
      if (!open || (event.pointerType === 'mouse' && event.button !== 0)) return;
      start = { id: event.pointerId, y: event.clientY, t: event.timeStamp, lastY: event.clientY, lastT: event.timeStamp, dragging: false };
    };
    const move = (event) => {
      if (!start || event.pointerId !== start.id) return;
      const dy = event.clientY - start.y;
      if (!start.dragging) {
        if (Math.abs(dy) < DRAG_LOCK_PX) return;
        start.dragging = true;
        grip.setPointerCapture?.(event.pointerId);
        panel.style.transition = 'none';
        if (backdrop) backdrop.style.transition = 'none';
      }
      event.preventDefault();
      start.vy = (event.clientY - start.lastY) / Math.max(1, event.timeStamp - start.lastT);
      start.lastY = event.clientY;
      start.lastT = event.timeStamp;
      moveTo(dy);
    };
    const up = (event) => {
      if (!start || event.pointerId !== start.id) return;
      const { dragging, y, vy = 0 } = start;
      start = null;
      if (!dragging) return;
      // The release ends the drag, not a tap: the click that follows is swallowed.
      const swallow = (click) => { click.preventDefault(); click.stopPropagation(); };
      grip.addEventListener('click', swallow, { capture: true, once: true });
      setTimeout(() => grip.removeEventListener('click', swallow, true), 300);
      const dy = event.clientY - y;
      if (event.type !== 'pointercancel' && (dy > panel.offsetHeight * DRAG_CLOSE_SHARE || vy > FLICK_PX_MS)) {
        // Hand the slide back to the stylesheet from where the finger left it.
        panel.style.transition = '';
        if (backdrop) backdrop.style.transition = '';
        requestAnimationFrame(() => {
          panel.style.transform = '';
          if (backdrop) backdrop.style.opacity = '';
          (onDragClose || (() => closeShelf()))();
        });
        return;
      }
      reset(true);
    };
    grip.addEventListener('pointerdown', down);
    window.addEventListener('pointermove', move, { passive: false });
    window.addEventListener('pointerup', up);
    window.addEventListener('pointercancel', up);
    dropGrip = () => {
      grip.removeEventListener('pointerdown', down);
      window.removeEventListener('pointermove', move);
      window.removeEventListener('pointerup', up);
      window.removeEventListener('pointercancel', up);
    };
  }

  // The edge-swipe helper takes hold of a drawer as soon as it registers (one opened by a swipe
  // joins under the finger), so a shelf that is placed on opening registers once it is placed;
  // a persistent one (it also opens from its edge) registers now.
  function registerSwipe() {
    if (!swipe || removeDrawer) return;
    const { close: closeFromSwipe, ...rest } = swipe;
    removeDrawer = addDrawer({
      ...rest,
      side,
      panel,
      backdrop,
      close: closeFromSwipe || (() => closeShelf()),
    });
  }
  if (persistent) registerSwipe();

  return {
    open: openShelf,
    close: closeShelf,
    destroy,
    isOpen: () => open,
  };
}
