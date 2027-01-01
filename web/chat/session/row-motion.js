// Rows that glide to their new place after a list is redrawn. `watchPlaces(list)` notes where every
// element with a `data-place` key is; the returned function, called after the redraw, moves each one
// from its old place to the new one, lets a new one appear, and sends one whose section is closed
// into that section's heading, behind every heading (`into(key)` names the heading's place key). The rows of
// the section just opened (`opened`, its heading's place key) come out of that heading the same way. `over` is the row the
// person changed: it passes over the others. `closing` is for a list whose leaving rows can't be
// drawn apart (a table): the rest moves up in their time. Nothing moves for someone who asked their device for
// less motion. Speed and curve are the app's shared ones.

import { motion } from '../../components/motion/motion.js';

export function watchPlaces(list) {
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return () => {};
  const frame = list.getBoundingClientRect();
  const seen = (box) => box.height > 0 && box.bottom > frame.top && box.top < frame.bottom;
  const before = new Map();
  for (const el of list.querySelectorAll('[data-place]')) before.set(el.dataset.place, { el, box: el.getBoundingClientRect() });
  // A row's look while it is behind its heading.
  const tucked = (heading, box) => ({ opacity: 0, transform: `translateY(${heading.top + heading.height / 2 - (box.top + box.height / 2)}px) scale(0.92, 0.5)` });
  return ({ over = null, into = () => null, opened = null, closing = false } = {}) => {
    const { openMs, closeMs, easing } = motion();
    const found = new Map();
    for (const el of list.querySelectorAll('[data-place]')) found.set(el.dataset.place, { el, box: el.getBoundingClientRect() });
    // A section closing takes its rows away and moves the rest up in the same time.
    const closed = closing || [...before.keys()].some((place) => !found.has(place) && found.has(into(place)));
    for (const [place, now] of found) {
      const old = before.get(place);
      if (!old) {
        // From where the heading was: it may travel too, and its rows stay below it all the way.
        const heading = opened && into(place) === opened ? before.get(opened) : null;
        if (seen(now.box)) now.el.animate([heading ? tucked(heading.box, now.box) : { opacity: 0, transform: 'translateY(-8px)' }, { opacity: 1, transform: 'none' }], { duration: openMs, easing });
        continue;
      }
      const dy = old.box.top - now.box.top;
      if (Math.abs(dy) < 1 || !(seen(old.box) || seen(now.box))) continue;
      // The row that was changed passes over the ones it crosses.
      const carried = place === over;
      if (carried) now.el.classList.add('is-moving');
      const glide = now.el.animate([{ transform: `translateY(${dy}px)` }, { transform: 'none' }], { duration: closed ? closeMs : openMs, easing });
      // A heading's rest is told as the end of a style's own motion is, so the list's faded edge is
      // measured again (web/components/scrollbars/scrollbars.js).
      glide.finished.catch(() => {}).finally(() => {
        now.el.classList.remove('is-moving');
        now.el.dispatchEvent(new Event('transitionend', { bubbles: true }));
      });
    }
    // The rows on their way out: above the other rows, under the headings (shelf.css), cut at the content's end.
    let layer = null;
    for (const [place, old] of before) {
      const heading = found.has(place) ? null : found.get(into(place));
      if (!heading || !seen(old.box)) continue;
      if (!layer) {
        layer = Object.assign(document.createElement('div'), { className: 'chat-shelf-leaving' });
        heading.el.parentElement.append(layer);
      }
      const home = layer.getBoundingClientRect();
      const ghost = old.el.cloneNode(true);
      for (const el of [ghost, ...ghost.querySelectorAll('[data-id]')]) { el.removeAttribute('data-place'); el.removeAttribute('data-id'); }
      ghost.inert = true;
      ghost.setAttribute('aria-hidden', 'true');
      Object.assign(ghost.style, {
        position: 'absolute', margin: '0', pointerEvents: 'none',
        left: old.box.left - home.left + 'px', top: old.box.top - home.top + 'px', width: old.box.width + 'px', height: old.box.height + 'px',
      });
      layer.append(ghost);
      ghost.animate([{ opacity: 1, transform: 'none' }, tucked(heading.box, old.box)], { duration: closeMs, easing })
        .finished.catch(() => {}).finally(() => { ghost.remove(); if (!layer.childElementCount) layer.remove(); });
    }
  };
}
