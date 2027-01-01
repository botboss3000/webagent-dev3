// A corner of cards, newest first (docs/agent-notifications.md, "Pop-ups"): three show in full, the rest
// lie stacked behind the first and the last of them. Small arrows with a count go through the
// stack and "Close all" empties it. Up and down (wheel, two fingers, a drag) goes through it too;
// sideways dismisses a card. The gap between two cards belongs to the nearest one, never to the
// page behind. A card's time counts only while it shows in full and nobody points at the corner.
import { icon } from '../icon/icon.js';

const SHOW = 3;
const PEEK = 8;
const GAP = 8;
const TICK_MS = 250;
const LEAVE_MS = 260;
// Part of a card's width a sideways drag must pass to dismiss it; a quick flick needs less.
const FAR = 0.3;
const FLICK_PX = 30;
const FLICK_SPEED = 0.5;
const STEP_PX = 46;
// A card that just slid under the pointer does not take the click meant for another.
const SETTLE_MS = 400;

function el(tag, className) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  return node;
}

/**
 * `side` is the edge cards leave to, 'left' or 'right'. `onLeave(id, dismissed)` says a card left:
 * `dismissed` when the person closed it, false when its time was over.
 */
export function createNoticeStack({ side = 'right', label = 'Notifications', onLeave = () => {} } = {}) {
  const outward = side === 'left' ? -1 : 1;
  const element = el('section', 'notice-stack');
  element.dataset.side = side;
  element.setAttribute('aria-label', label);
  element.hidden = true;
  const holder = el('div', 'notice-stack-cards');
  const up = control('up', 'Show newer notifications', () => step(-1));
  const down = control('down', 'Show older notifications', () => step(1));
  const all = el('button', 'notice-stack-all');
  all.type = 'button';
  all.textContent = 'Close all';
  all.addEventListener('click', () => { for (const card of [...cards]) leave(card, outward, true); layout(); });
  down.box.prepend(all);
  element.append(holder, up.box, down.box);

  // {id, node, seconds, held, seen, x, y, scale, height}, newest first.
  const cards = [];
  let offset = 0;
  // When a card last came to stand where it did not before.
  let moved = 0;
  let busy = false;

  function control(way, text, onClick) {
    const box = el('div', 'notice-stack-control');
    box.dataset.way = way;
    const button = el('button');
    button.type = 'button';
    button.setAttribute('aria-label', text);
    button.innerHTML = icon('caret', 14);
    const count = el('span');
    button.append(count);
    button.addEventListener('click', onClick);
    box.append(button);
    return { box, button, count };
  }

  const place = (card) => { card.node.style.transform = `translate(${card.x}px, ${card.y}px) scale(${card.scale})`; };
  const step = (by) => { offset += by; layout(); };

  /** Puts every card where it belongs; the page order follows the visible one, for the keyboard. */
  function layout() {
    const most = Math.max(0, cards.length - SHOW);
    offset = Math.max(0, Math.min(offset, most));
    element.hidden = !cards.length && !holder.childElementCount;
    element.classList.toggle('many', cards.length > SHOW);
    const last = Math.min(offset + SHOW, cards.length) - 1;
    const top = PEEK * Math.min(2, offset);
    let y = top;
    for (const card of cards) {
      card.node.style.height = '';
      card.height = card.node.offsetHeight;
    }
    for (let at = offset; at <= last; at += 1) { cards[at].y = y; y += cards[at].height + GAP; }
    const end = y - GAP;
    cards.forEach((card, at) => {
      const stands = at >= offset && at <= last ? card.y : null;
      if (stands !== null && stands !== card.stood) moved = Date.now();
      card.stood = stands;
      const behind = at < offset ? offset - at : at > last ? at - last : 0;
      const front = cards[at < offset ? offset : last];
      const depth = Math.min(behind, 2);
      const height = behind ? front.height : card.height;
      if (at < offset) card.y = top - PEEK * depth;
      else if (at > last) card.y = end - height + PEEK * depth;
      card.scale = 1 - 0.05 * depth;
      const { style } = card.node;
      style.transformOrigin = at < offset ? 'top' : 'bottom';
      style.height = height + 'px';
      style.opacity = behind > 2 ? 0 : 1;
      style.zIndex = 50 - behind;
      card.node.inert = behind > 0;
      card.node.classList.toggle('behind', behind > 0);
      place(card);
    });
    up.box.style.top = top - 12 + 'px';
    down.box.style.top = end - 11 + 'px';
    holder.style.height = Math.max(0, end + PEEK * Math.min(2, cards.length - 1 - last)) + 'px';
    up.button.disabled = !offset;
    down.button.disabled = offset >= most;
    up.count.textContent = offset;
    down.count.textContent = most - offset;
  }

  function leave(card, way, dismissed) {
    const at = cards.indexOf(card);
    if (at < 0) return;
    cards.splice(at, 1);
    const { node } = card;
    node.classList.remove('dragging');
    node.classList.add('leaving');
    node.inert = true;
    card.x = way * 420;
    node.style.opacity = 0;
    place(card);
    setTimeout(() => { node.remove(); if (!cards.length) layout(); }, LEAVE_MS);
    onLeave(card.id, dismissed);
  }

  const byId = (id) => cards.find((card) => card.id === id);

  /** The card under `target`, or beside the gap at `y`. */
  function cardAt(target, y) {
    const own = cards.find((card) => card.node.contains(target));
    if (own) return own;
    if (!holder.contains(target)) return null;
    const away = (card) => { const box = card.node.getBoundingClientRect(); return Math.max(box.top - y, y - box.bottom); };
    return cards.slice(offset, offset + SHOW).sort((one, other) => away(one) - away(other))[0] || null;
  }

  const far = (card) => Math.abs(card.x) > card.node.offsetWidth * FAR;
  function drag(card, x) {
    card.node.classList.add('dragging');
    card.x = x;
    card.node.style.opacity = 1 - Math.min(0.7, Math.abs(x) / 400);
    place(card);
  }
  function rest(card) {
    card.node.classList.remove('dragging');
    card.x = 0;
    layout();
  }

  // Finger or mouse.
  let hold = null;
  let swallow = false;
  element.addEventListener('pointerdown', (event) => {
    if (event.button !== 0 || event.target.closest('input, textarea')) return;
    const card = cardAt(event.target, event.clientY);
    if (!card) return;
    hold = { card, pointer: event.pointerId, x: event.clientX, y: event.clientY, at: event.timeStamp, way: '' };
    busy = true;
  });
  element.addEventListener('pointermove', (event) => {
    if (hold?.pointer !== event.pointerId) return;
    const x = event.clientX - hold.x;
    const y = event.clientY - hold.y;
    if (!hold.way) {
      if (Math.hypot(x, y) < 7) return;
      hold.way = Math.abs(x) > Math.abs(y) ? 'x' : 'y';
      swallow = true;
      try { element.setPointerCapture(event.pointerId); } catch { /* The card just left. */ }
    }
    if (hold.way === 'x') drag(hold.card, x);
    else if (Math.abs(y) > STEP_PX) { step(y < 0 ? 1 : -1); hold.y = event.clientY; }
  });
  for (const type of ['pointerup', 'pointercancel']) {
    window.addEventListener(type, (event) => {
      if (hold?.pointer !== event.pointerId) return;
      const { card, way, x, at } = hold;
      hold = null;
      busy = false;
      setTimeout(() => { swallow = false; }, 0);
      if (way !== 'x' || !cards.includes(card)) return;
      const path = Math.abs(event.clientX - x);
      const quick = path > FLICK_PX && path / (event.timeStamp - at) > FLICK_SPEED;
      if (type === 'pointerup' && (far(card) || quick)) { leave(card, Math.sign(card.x), true); layout(); } else rest(card);
    });
  }
  element.addEventListener('click', (event) => {
    const inCard = holder.contains(event.target);
    if (swallow || (inCard && event.detail > 0 && Date.now() - moved < SETTLE_MS)) { event.preventDefault(); event.stopPropagation(); }
  }, true);

  // Two fingers on a touchpad. The glide after a swipe must not hit the next card, so it is
  // ignored until it ends.
  let wheel = null;
  let wheelEnd = 0;
  element.addEventListener('wheel', (event) => {
    if (event.ctrlKey) return;
    event.preventDefault();
    clearTimeout(wheelEnd);
    wheelEnd = setTimeout(() => {
      if (wheel?.card && cards.includes(wheel.card)) rest(wheel.card);
      wheel = null;
      busy = false;
    }, 160);
    busy = true;
    wheel ||= { way: Math.abs(event.deltaX) > Math.abs(event.deltaY) ? 'x' : 'y', gone: false, y: 0, last: 0, card: null };
    if (wheel.gone) return;
    if (wheel.way === 'x') {
      const card = (wheel.card ||= cardAt(event.target, event.clientY));
      if (!card) return;
      drag(card, card.x - event.deltaX);
      if (far(card)) { wheel.gone = true; leave(card, Math.sign(card.x), true); layout(); }
      return;
    }
    wheel.y += event.deltaY;
    if (Math.abs(wheel.y) > 50 && event.timeStamp - wheel.last > 180) {
      step(Math.sign(wheel.y));
      wheel.y = 0;
      wheel.last = event.timeStamp;
    }
  }, { passive: false });
  // A browser that started to scroll the page cancels the drag: the corner keeps every touch.
  element.addEventListener('touchmove', (event) => { if (event.cancelable) event.preventDefault(); }, { passive: false });

  const mouse = window.matchMedia('(hover: hover)');
  setInterval(() => {
    if (!cards.length || busy || document.hidden || element.matches(':focus-within') || (mouse.matches && element.matches(':hover'))) return;
    for (const card of cards.slice(offset, offset + SHOW)) {
      if (!card.seconds || card.held) continue;
      card.seen += TICK_MS / 1000;
      if (card.seen >= card.seconds) { leave(card, outward, false); layout(); }
    }
  }, TICK_MS);
  window.addEventListener('resize', layout);

  return {
    element,
    /** Shows `node` as the newest card; `seconds` 0 keeps it until it is closed. One with the same id is replaced. */
    add(id, node, seconds = 0) {
      const old = byId(id);
      if (old) { old.node.remove(); cards.splice(cards.indexOf(old), 1); }
      node.classList.add('notice-stack-card', 'dragging');
      const card = { id, node, seconds, held: false, seen: 0, x: outward * 360, y: 0, scale: 1, height: 0 };
      cards.unshift(card);
      offset = 0;
      element.hidden = false;
      holder.prepend(node);
      place(card);
      void node.offsetHeight;
      node.classList.remove('dragging');
      card.x = 0;
      layout();
    },
    /** Takes a card away without calling it dismissed. */
    remove(id) { const card = byId(id); if (card) { leave(card, outward, false); layout(); } },
    /** Keeps a card that is being answered. */
    hold(id, on = true) { const card = byId(id); if (card) { card.held = on; card.seen = 0; } },
    has: (id) => Boolean(byId(id)),
    ids: () => cards.map((card) => card.id),
    layout,
  };
}
