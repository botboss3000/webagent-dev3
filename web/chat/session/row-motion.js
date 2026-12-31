// Rows that glide to their new place after a list is redrawn. `watchPlaces(list)` notes where every
// element with a `data-place` key is; the returned function, called after the redraw, moves each one
// from its old place to the new one, lets a new one appear, and sends one whose section is closed
// into that section's heading, behind every heading (`into(key)` names the heading's place key). `over` is the row the
// person changed: it passes over the others. Nothing moves for someone who asked their device for
// less motion.

const MOVE_MS = 280;
const EASING = 'cubic-bezier(0.22, 1, 0.36, 1)';

export function watchPlaces(list) {
  if (matchMedia('(prefers-reduced-motion: reduce)').matches) return () => {};
  const frame = list.getBoundingClientRect();
  const seen = (box) => box.height > 0 && box.bottom > frame.top && box.top < frame.bottom;
  const before = new Map();
  for (const el of list.querySelectorAll('[data-place]')) before.set(el.dataset.place, { el, box: el.getBoundingClientRect() });
  return ({ over = null, into = () => null } = {}) => {
    const found = new Map();
    for (const el of list.querySelectorAll('[data-place]')) found.set(el.dataset.place, { el, box: el.getBoundingClientRect() });
    for (const [place, now] of found) {
      const old = before.get(place);
      if (!old) {
        if (seen(now.box)) now.el.animate([{ opacity: 0, transform: 'translateY(-8px)' }, { opacity: 1, transform: 'none' }], { duration: MOVE_MS, easing: EASING });
        continue;
      }
      const dy = old.box.top - now.box.top;
      if (Math.abs(dy) < 1 || !(seen(old.box) || seen(now.box))) continue;
      // The row that was changed passes over the ones it crosses.
      const carried = place === over;
      if (carried) now.el.classList.add('is-moving');
      const motion = now.el.animate([{ transform: `translateY(${dy}px)` }, { transform: 'none' }], { duration: MOVE_MS, easing: EASING });
      // A heading's rest is told as the end of a style's own motion is, so the list's faded edge is
      // measured again (web/components/scrollbars/scrollbars.js).
      motion.finished.catch(() => {}).finally(() => {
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
      const dy = heading.box.top + heading.box.height / 2 - (old.box.top + old.box.height / 2);
      ghost.animate([{ opacity: 1, transform: 'none' }, { opacity: 0, transform: `translateY(${dy}px) scale(0.92, 0.5)` }], { duration: MOVE_MS, easing: EASING })
        .finished.catch(() => {}).finally(() => { ghost.remove(); if (!layer.childElementCount) layer.remove(); });
    }
  };
}
