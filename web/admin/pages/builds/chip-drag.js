'use strict';
// Dragging a waiting build's chip to another place in the queue. A mouse drags at once; a finger first holds the chip, which
// opens its panel (chip-menu.js), and then moves, so a swipe still scrolls the lane. All lanes share one queue: a chip may be
// dropped beside a waiting chip of any lane. Nothing moves here: `drop` asks first and sends the change.
import {drifted} from './chip-menu.js';

/** How near a lane's edge (px) the pointer scrolls it while dragging. */
const EDGE_PX = 32;

/** Where a drop between two waiting jobs puts `jobId`: `previous` and `next` are the job IDs beside the gap, or null. Ahead of
    the next one when that is a move forward, behind the previous one when it is a move back, null when it is there already. */
export function dropPlace(jobId, previous, next, line) {
  const at = id => line.findIndex(job => job.job_id === id), own = at(jobId);
  if (own < 0) return null;
  if (next && at(next) >= 0 && at(next) < own) return {place: 'before', target_job_id: next};
  if (previous && at(previous) > own) return {place: 'after', target_job_id: previous};
  return null;
}

/** What a move does to the line: its new place (from 1) and the jobs that change sides with it. */
export function moveEffect(jobId, to, line) {
  const own = line.findIndex(job => job.job_id === jobId), target = line.findIndex(job => job.job_id === to.target_job_id);
  if (own < 0 || target < 0) return null;
  const forward = target < own;
  return {forward, position: target + 1, passed: forward ? line.slice(target, own) : line.slice(own + 1, target + 1)};
}

/** The confirm window's words for a move. */
export function moveQuestion(name, effect, total, nameOf) {
  const names = effect.passed.slice(0, 5).map(nameOf), more = effect.passed.length - names.length;
  const listed = more ? names.join(', ') + ' and ' + more + ' more' : names.length > 1 ? names.slice(0, -1).join(', ') + ' and ' + names[names.length - 1] : names[0];
  return {title: 'Move ' + name + ' to place ' + effect.position + ' of ' + total + '?',
    text: effect.forward ? 'It then starts before ' + listed + '.' : 'Then ' + listed + (effect.passed.length > 1 ? ' start' : ' starts') + ' before it.'};
}

/** `list` holds the lanes; `line()` is the waiting line, empty while nothing may change; `menu` the chip panel; `drop(jobId, to)`
    takes a finished drag; `ended()` lets the page draw what it held back while `busy()`. */
export function createChipDrag({list, line, menu, drop, ended}) {
  let press = null; // {chip, id, x, y, touch, pointer}
  let drag = null; // {ghost, to, timer, x, y}
  let endedAt = -1000; // by the events' own clock: on a slow computer the click after a drop is handled late
  const waiting = id => line().some(job => job.job_id === id);
  const unmark = () => { for (const node of list.querySelectorAll('.drop-before,.drop-after')) node.classList.remove('drop-before', 'drop-after'); };

  // The gap under the pointer: in the lane at its height, between the waiting chips there other than the dragged one.
  function aim() {
    unmark();
    drag.to = null;
    const strip = [...list.querySelectorAll('.qstrip')].find(node => { const box = node.getBoundingClientRect(); return drag.y >= box.top - 4 && drag.y <= box.bottom + 4; });
    if (!strip) return;
    const chips = [...strip.querySelectorAll('.qchip')].filter(node => node.dataset.job !== press.id && waiting(node.dataset.job));
    const index = chips.findIndex(node => { const box = node.getBoundingClientRect(); return drag.x < box.left + box.width / 2; });
    const next = index < 0 ? null : chips[index], previous = index < 0 ? chips[chips.length - 1] : chips[index - 1];
    drag.to = dropPlace(press.id, previous?.dataset.job, next?.dataset.job, line());
    if (drag.to) (drag.to.place === 'before' ? next : previous).classList.add('drop-' + drag.to.place);
  }
  function follow(event) {
    drag.x = event.clientX;
    drag.y = event.clientY;
    drag.ghost.style.transform = 'translate(' + (drag.x + 8) + 'px,' + (drag.y - 34) + 'px)';
    aim();
  }
  function begin(event) {
    menu.close(false);
    const ghost = press.chip.cloneNode(true);
    ghost.classList.add('qchip-ghost');
    ghost.removeAttribute('data-job');
    ghost.setAttribute('aria-hidden', 'true');
    ghost.tabIndex = -1;
    list.append(ghost);
    press.chip.classList.add('dragging');
    try { press.chip.setPointerCapture(press.pointer); } catch { /* the pointer has just gone */ }
    // Near an edge the lane under the pointer scrolls on, also while the pointer rests.
    const timer = setInterval(() => {
      for (const strip of list.querySelectorAll('.qstrip')) {
        const box = strip.getBoundingClientRect();
        if (drag.y < box.top || drag.y > box.bottom) continue;
        const by = drag.x < box.left + EDGE_PX ? -8 : drag.x > box.right - EDGE_PX ? 8 : 0;
        if (by) { strip.scrollLeft += by; aim(); }
      }
    }, 30);
    drag = {ghost, to: null, timer, x: 0, y: 0};
    follow(event);
  }
  function finish(dropped, at = performance.now()) {
    if (!press) return;
    const {id, chip} = press, to = dropped ? drag?.to : null;
    if (drag) {
      endedAt = at;
      clearInterval(drag.timer);
      drag.ghost.remove();
      chip.classList.remove('dragging');
      unmark();
    }
    press = drag = null;
    // After the click that ends the press: it must still find its chip.
    setTimeout(ended, 60);
    if (to) drop(id, to);
  }

  function bind(signal) {
    list.addEventListener('pointerdown', event => {
      const chip = event.target.closest?.('.qchip');
      if (press || !chip || event.button > 0 || !event.isPrimary || !waiting(chip.dataset.job) || line().length < 2) return;
      press = {chip, id: chip.dataset.job, x: event.clientX, y: event.clientY, touch: event.pointerType !== 'mouse', pointer: event.pointerId};
    }, {signal, passive: true});
    // On the window: the pointer leaves the chip, and the release may come anywhere.
    window.addEventListener('pointermove', event => {
      if (!press || event.pointerId !== press.pointer) return;
      if (drag) follow(event);
      else if (drifted(press, {x: event.clientX, y: event.clientY})) {
        if (!press.touch || menu.id() === press.id) begin(event); else finish(false);
      }
    }, {signal, passive: true});
    window.addEventListener('pointerup', event => { if (event.pointerId === press?.pointer) finish(true, event.timeStamp); }, {signal});
    window.addEventListener('pointercancel', event => { if (event.pointerId === press?.pointer) finish(false); }, {signal});
    window.addEventListener('blur', () => finish(false), {signal});
    window.addEventListener('keydown', event => { if (drag && event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); finish(false); } }, {signal, capture: true});
    // A finger that holds the chip drags it: the lane does not scroll, and the page does not swipe from the screen's edge. Its
    // swipe listens on the document while the event comes down (components/drawer-swipe), so this stands before it, on the window.
    window.addEventListener('touchmove', event => {
      if (!press || !drag && menu.id() !== press.id) return;
      event.stopPropagation();
      if (event.cancelable) event.preventDefault();
    }, {signal, capture: true, passive: false});
    // The release after a drag is not a press on a chip.
    list.addEventListener('click', event => { if (event.timeStamp - endedAt < 300) { event.preventDefault(); event.stopPropagation(); } }, {signal, capture: true});
    signal?.addEventListener('abort', () => finish(false));
  }
  return {bind, busy: () => Boolean(press)};
}
