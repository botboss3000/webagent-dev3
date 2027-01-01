// Phone drawer swipe: the one touch gesture that opens and closes the sidebar and the chat
// shelves, and opens the chat's bottom sheet (Chat options) with a swipe up from the lower edge. A drawer follows the finger: a swipe in from its screen edge pulls it out as far
// as the finger goes, and a swipe on an open drawer (anywhere on screen, its backdrop
// included) pushes it back. On release it settles the way the finger was last moving: on
// toward open, or back toward closed to cancel. The backdrop fades with the drawer, and a
// drawer pulled past fully open stretches on the shared rubber band's overswipe profile.
//
// Drawers register with addDrawer(spec), and the newest open one takes a touch:
//   { side: 'left' | 'right' | 'bottom',   the screen edge the drawer lives on (a bottom drawer
//                                           opens by a swipe up from the lower edge and follows the
//                                           finger up; once open it closes by its own grip, so a
//                                           swipe on it scrolls its content)
//     isOpen: () => bool,                   (default: open while registered)
//     panel, backdrop: element or () => element,
//     close: () => void,
//     back, canBack: () => void, () => bool, optional, for an open left drawer: while canBack() says so, a
//                                           swipe in from its edge runs back once it is distance_px in
//     open: () => void,                     optional: also opens from the edge; afterwards an
//                                           open drawer on that side (this one, or one that
//                                           registers as it opens, even a moment later while
//                                           the finger is still down) follows the finger
//     trigger: () => void,                  instead of open, for a page with no drawer (the
//                                           chat on a phone): fires after distance_px inward
//     follow: element or () => element,     with trigger: this element slides with the finger,
//             or [{element, base, style}]     or a strip of them (the phone's two views), each
//                                           moved by the drag plus its resting offset `base`;
//                                           `style({at, inward, sign})` may return its own
//                                           {transform, opacity} (scale, fade) for that entry
//                                           and the trigger fires on release past distance_px
//                                           unless the finger turned back; short of it, it
//                                           springs back
//     begin: () => void,                     optional: once the gesture locks, before the strip
//                                           first moves (reveal the view arriving behind it)
//     settle: (fired) => void,               optional: after release, told whether it fired
//     enabled: () => bool }                 whether the edge may open it now
// It returns a remover. Zone, lock and reverse distance are edge_swipe in
// config/web/rubber-band.json. Listens in the capture phase so a page that stops a touch
// cannot hide it; a sideways drag is claimed for its whole length (preventDefault), so it neither
// scrolls nor lets Chrome go back, and an up-down one is left to scroll. What scrolls or stretches by
// script (rubber-band.js, footer-gesture-forward.js) leaves a claimed move alone.
// Bottom: the up-down part must be at least horizontal_ratio of the sideways part, and only an
// upward swipe opens (a downward one from the edge is left alone).
// A row marked [data-swipe-row] (the session shelf's swipe actions) keeps its own leftward
// swipe, and every swipe while its actions show (data-swipe-row="open").

import { band, rubberBand, springTransition } from '../rubber-band/rubber-band.js';

// The same phone width the shell uses to show the chat as its own page.
const MOBILE = '(max-width: 800px)';
const drawers = [];
let gesture = null;
// Undoes the hold on the page's own scrolling, while a swipe has it.
let unfreeze = null;

const value = (item) => (typeof item === 'function' ? item() : item);
const isMobile = () => {
  try { return window.matchMedia(MOBILE).matches; } catch { return true; }
};
const openDrawer = (side) => [...drawers].reverse()
  .find((spec) => (!side || spec.side === side) && value(spec.panel) && (spec.isOpen ? spec.isOpen() : true));
const vertical = (side) => side === 'bottom';
// An edge opener on `side` that may open now.
const openerFor = (side) => [...drawers].reverse()
  .find((spec) => spec.side === side && (spec.open || spec.trigger) && (spec.enabled ? spec.enabled() : true));

export function addDrawer(spec) {
  drawers.push(spec);
  if (drawers.length === 1) listen();
  // A drawer that loads its code first arrives after the swipe began: it joins under the finger.
  if (gesture?.waiting && spec.side === gesture.opener.side) {
    gesture.waiting = false;
    gesture.held = hold(spec, true);
    place(gesture.held, gesture.dx);
  }
  return () => {
    const index = drawers.indexOf(spec);
    if (index >= 0) drawers.splice(index, 1);
  };
}

// Takes hold of an open drawer: its closed offset, starting position and the stretch fill.
function hold(spec, startClosed) {
  const panel = value(spec.panel);
  const backdrop = value(spec.backdrop);
  const sign = spec.side === 'left' ? -1 : 1;
  const axis = vertical(spec.side) ? 'Y' : 'X';
  // `width` is the drawer's travel: its width, or a bottom drawer's height.
  const width = (axis === 'Y' ? panel.offsetHeight : panel.offsetWidth) || 280;
  panel.style.transition = 'none';
  if (backdrop) backdrop.style.transition = 'none';
  // The edge side of the panel, filled with its own background as far as it can stretch.
  const style = getComputedStyle(panel);
  const base = style.boxShadow === 'none' ? '' : `, ${style.boxShadow}`;
  const fill = sign * Math.max(width, 200);
  panel.style.boxShadow = `${axis === 'Y' ? `0 ${fill}px` : `${fill}px 0`} 0 0 ${style.backgroundColor}${base}`;
  return { spec, panel, backdrop, sign, axis, width, from: startClosed ? sign * width : 0, at: 0 };
}

function place(held, dx) {
  const { panel, backdrop, sign, axis, width, from } = held;
  let at = from + dx;
  // Past fully open (offset 0) it stretches; past fully closed it stops.
  if (sign * at < 0) at = rubberBand().overswipe.enabled ? band(at, 'overswipe') : 0;
  else if (sign * at > width) at = sign * width;
  held.at = at;
  panel.style.transform = `translate${axis}(${at}px)`;
  if (backdrop) backdrop.style.opacity = String(Math.min(1, 1 - Math.abs(at) / width));
}

function settle(held, closing) {
  const { spec, panel, backdrop, sign } = held;
  const stretched = sign * held.at < 0;
  panel.style.transition = stretched ? springTransition() : '';
  if (backdrop) backdrop.style.transition = '';
  // The class change and the cleared offset land together, so the drawer slides on from
  // where the finger left it.
  if (closing) spec.close();
  panel.style.transform = '';
  if (backdrop) backdrop.style.opacity = '';
  const clean = () => { panel.style.transition = ''; panel.style.boxShadow = ''; };
  if (stretched) setTimeout(clean, rubberBand().spring.release_ms);
  else panel.style.boxShadow = '';
}

/* Stops what the finger began on from scrolling for the rest of the touch. A phone that took the first few
   pixels as a scroll goes on with it whatever the page answers; nothing that may scroll ends it. */
function freeze(target) {
  const held = [];
  for (let node = target; node?.style && node.nodeType === 1; node = node.parentElement) {
    if (node.scrollHeight <= node.clientHeight || !/auto|scroll/.test(getComputedStyle(node).overflowY)) continue;
    held.push([node, node.style.overflowY]);
    node.style.overflowY = 'hidden';
  }
  return () => { for (const [node, before] of held) node.style.overflowY = before; };
}

function thaw() {
  unfreeze?.();
  unfreeze = null;
}

// From here on the touch moves the drawer or the view only.
function claim(event) {
  if (event.cancelable) { event.preventDefault(); return; }
  // Too late to refuse the scroll: it is stopped, and the page's own touch scrolling never hears of the move.
  unfreeze ||= freeze(gesture.target);
  event.stopPropagation?.();
}

function onStart(event) {
  gesture = null;
  thaw();
  if (!isMobile() || !event.touches || event.touches.length !== 1) return;
  const touch = event.touches[0];
  const open = openDrawer();
  // An open bottom drawer handles its own touches (its grip closes it, its content scrolls).
  if (open && vertical(open.side)) return;
  const { start_zone_px: zone } = rubberBand().edge_swipe;
  let across = null;
  let up = null;
  if (!open) {
    // A corner start may be either: the direction of travel picks once the swipe locks.
    if (touch.clientX <= zone) across = openerFor('left');
    else if (touch.clientX >= window.innerWidth - zone) across = openerFor('right');
    if (touch.clientY >= window.innerHeight - zone) up = openerFor('bottom');
    if (!across && !up) return;
  }
  gesture = { open, opener: across, up, target: event.target, startX: touch.clientX, startY: touch.clientY, lastX: touch.clientX, lastY: touch.clientY, dir: 0, locked: false, held: null };
}

function onMove(event) {
  if (!gesture) return;
  if (!event.touches || event.touches.length !== 1) { cancel(); return; }
  // The page already changed under the finger: the rest of the touch does nothing.
  if (gesture.spent) { claim(event); return; }
  const touch = event.touches[0];
  const dx = touch.clientX - gesture.startX;
  const dy = touch.clientY - gesture.startY;
  const { start_zone_px: zone, lock_px: lock, horizontal_ratio: ratio, reverse_px: reverse, distance_px: distance } = rubberBand().edge_swipe;
  if (!gesture.locked) {
    if (Math.max(Math.abs(dx), Math.abs(dy)) < lock) return;
    const sideways = Math.abs(dx) >= Math.abs(dy) * ratio;
    const upward = dy < 0 && Math.abs(dy) >= Math.abs(dx) * ratio;
    // A swipe up from the lower edge opens the bottom drawer; it travels on the up-down axis.
    if (gesture.up && upward && !(gesture.opener && sideways)) { gesture.opener = gesture.up; gesture.axis = 'Y'; }
    else if (!sideways || (!gesture.open && !gesture.opener)) { gesture = null; return; }
    const swipeRow = gesture.open && gesture.target?.closest?.('[data-swipe-row]');
    if (swipeRow && (dx < 0 || swipeRow.dataset.swipeRow === 'open')) { gesture = null; return; }
    gesture.locked = true;
    // Only a drawer opened from the edge has an opener; an already-open drawer closes instead.
    gesture.opener?.begin?.();
    gesture.back = Boolean(gesture.open?.side === 'left' && dx > 0 && gesture.startX <= zone && gesture.open.canBack?.());
    if (gesture.back) { /* the drawer stays put: its content goes one list up */ }
    else if (gesture.open) gesture.held = hold(gesture.open, false);
    else if (gesture.opener.open) {
      gesture.opener.open();
      const opened = openDrawer(gesture.opener.side);
      if (opened) gesture.held = hold(opened, true);
      else gesture.waiting = true;
    }
  }
  claim(event);
  const onY = gesture.axis === 'Y';
  const d = onY ? dy : dx;
  gesture.dx = d;
  if (gesture.back) {
    if (dx >= distance) { gesture.spent = true; gesture.open.back(); }
    return;
  }
  // The way the finger is going, once it has gone reverse_px that way.
  const pos = onY ? touch.clientY : touch.clientX;
  const step = pos - (onY ? gesture.lastY : gesture.lastX);
  const keep = () => { if (onY) gesture.lastY = pos; else gesture.lastX = pos; };
  if (Math.abs(step) >= reverse) { gesture.dir = Math.sign(step); keep(); }
  else if (Math.sign(step) === gesture.dir) keep();
  if (gesture.held) { place(gesture.held, d); return; }
  if (gesture.waiting) return;
  const inward = gesture.opener.side === 'left' ? dx : -dx;
  // A page switch slides the views under the finger and decides on release. One view, or a
  // strip of them ([{element, base, style}]) so the phone's two views travel as neighbours;
  // `style({at, inward, sign})` may take over the transform (scale, fade) for that entry.
  const followers = gesture.followers || followersOf(value(gesture.opener.follow));
  if (followers.length) {
    if (!gesture.followers) {
      gesture.followers = followers;
      for (const { element } of followers) element.style.transition = 'none';
    }
    const at = Math.max(0, inward);
    const sign = gesture.opener.side === 'left' ? 1 : -1;
    for (const entry of followers) {
      const { element, base = 0, style } = entry;
      const look = typeof style === 'function' ? style({ at, inward, sign }) : null;
      element.style.transform = look?.transform || `translateX(${sign * at + base}px)`;
      // A single page fades as it moves; a pair brings its own look (or none, staying opaque).
      if (look && typeof look.opacity === 'number') element.style.opacity = String(look.opacity);
      else if (followers.length === 1) element.style.opacity = String(1 - Math.min(0.5, at / Math.max(1, window.innerWidth)));
    }
    gesture.inward = inward;
    return;
  }
  // Without one it fires once the swipe has come far enough in.
  if (inward >= distance) { const fire = gesture.opener.trigger; gesture.spent = true; fire(); }
}

/* The followed views: one element, or a strip of [{element, base}] (the phone's two views),
   where `base` is the element's resting offset in px. */
const followersOf = (follow) => (Array.isArray(follow) ? follow : [{ element: follow, base: 0 }])
  .filter((entry) => entry && entry.element);

// Puts the followed views back in place, sliding unless the page switch replaces them.
function releasePage(followers, animate) {
  for (const { element } of followers) {
    element.style.transition = animate ? springTransition() : '';
    element.style.transform = '';
    element.style.opacity = '';
  }
  if (animate) setTimeout(() => { for (const { element } of followers) element.style.transition = ''; }, rubberBand().spring.release_ms);
}

function onEnd() {
  thaw();
  if (!gesture) return;
  const { held, dir, followers, opener, inward } = gesture;
  gesture = null;
  if (followers) {
    const awayFromInward = opener.side === 'left' ? -1 : 1;
    const fire = inward >= rubberBand().edge_swipe.distance_px && dir !== awayFromInward;
    // A page switch keeps the strip where the finger left it: the host continues the slide
    // from those positions instead of snapping back first.
    if (fire) opener.trigger(); else releasePage(followers, true);
    opener.settle?.(fire);
    return;
  }
  if (!held) return;
  // Moving toward closed closes; moving toward open, or holding still, keeps the nearer end.
  const towardClosed = dir === held.sign;
  const closing = dir ? towardClosed : Math.abs(held.at) > held.width / 2;
  settle(held, closing);
}

function cancel() {
  thaw();
  const { held, followers, opener } = gesture || {};
  gesture = null;
  if (followers) {
    releasePage(followers, true);
    opener?.settle?.(false);
  }
  if (held) settle(held, held.from !== 0);
}

function listen() {
  const options = { passive: true, capture: true };
  document.addEventListener('touchstart', onStart, options);
  document.addEventListener('touchmove', onMove, { passive: false, capture: true });
  document.addEventListener('touchend', onEnd, options);
  document.addEventListener('touchcancel', cancel, options);
}
