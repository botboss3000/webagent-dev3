// Shared slide-in shelf: one panel and its backdrop sliding in from a screen edge inside a
// container (the page, or the card currently on stage), inheriting that container's clip.
// Left, right and bottom are implemented; top can be added through `side` and shelf.css.

import { addDrawer } from '../drawer-swipe/drawer-swipe.js';

const SIDES = new Set(['left', 'right', 'bottom']);

/**
 * Wraps `panel` (and optional `backdrop`) in the shared shelf behaviour. `side` is the edge the
 * panel comes in from (left, right or bottom). `container`, when set in `open(container)`, is the box it
 * opens inside. `home` gives a persistent shelf's resting place (`{ panel: { parent, next },
 * backdrop: { parent, next } }`): it returns there after closing; without `home` the panel and
 * backdrop are removed after sliding out. `swipe`, when given, registers the shelf with the
 * phone edge-swipe helper using the supplied open/close/enabled callbacks; that helper follows
 * sideways swipes, so a bottom shelf leaves its up-and-down swipe to its caller.
 * Returns `{ open(container), close({ after, immediate }), destroy(), isOpen() }`.
 */
export function createShelf({ side = 'right', panel, backdrop = null, container = null, home = null, swipe = null }) {
  if (!SIDES.has(side)) throw new Error(`Shelf side "${side}" is not supported yet`);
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
      return;
    }
    // Mark, place and let the browser compute the closed position before opening, so moving the
    // panel into a new container cannot skip the transform transition. That first position is
    // taken with transitions off: a persistent panel just marked, or one that was hidden until
    // now, would otherwise start sliding toward closed and the open would cancel into a jump.
    mark(true);
    panel.classList.remove('is-closing', 'is-open');
    backdrop?.classList.remove('is-closing', 'is-open');
    place(target);
    const held = [panel, backdrop].filter(Boolean).map((node) => [node, node.style.transition]);
    for (const [node] of held) node.style.transition = 'none';
    panel.getBoundingClientRect();
    backdrop?.getBoundingClientRect();
    for (const [node, value] of held) node.style.transition = value;
    panel.classList.add('is-open');
    backdrop?.classList.add('is-open');
    open = true;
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

  if (swipe && side !== 'bottom') {
    const { close: closeFromSwipe, ...rest } = swipe;
    removeDrawer = addDrawer({
      ...rest,
      side,
      panel,
      backdrop,
      close: closeFromSwipe || (() => closeShelf()),
    });
  }

  return {
    open: openShelf,
    close: closeShelf,
    destroy,
    isOpen: () => open,
  };
}
