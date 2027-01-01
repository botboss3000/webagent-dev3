// The phone edge swipe on a fake page: a swipe up from the lower edge opens a bottom drawer that
// follows the finger and settles the way it last moved; a swipe from mid-screen, a sideways one
// from the lower edge or one with the opener disabled does nothing; the left edge still opens
// its drawer sideways.

import test from 'node:test';
import assert from 'node:assert/strict';

const listeners = {};
globalThis.fetch = () => Promise.reject(new Error('offline'));
globalThis.window = { innerWidth: 390, innerHeight: 844, matchMedia: () => ({ matches: true }) };
globalThis.document = { addEventListener: (type, fn) => { listeners[type] = fn; } };
globalThis.getComputedStyle = () => ({ boxShadow: 'none', backgroundColor: 'rgb(1, 2, 3)' });

const { addDrawer } = await import('./drawer-swipe.js');

function drawerOn(side, size) {
  const panel = { offsetHeight: size, offsetWidth: size, style: {} };
  const backdrop = { style: {} };
  const state = { open: false, closed: 0, opened: 0 };
  let remove = null;
  const spec = {
    side,
    enabled: () => state.enabled !== false,
    // Opening registers the open drawer, as a shelf does once it is placed.
    open: () => {
      state.opened += 1;
      state.open = true;
      remove = addDrawer({ side, panel, backdrop, isOpen: () => state.open, close: () => { state.open = false; state.closed += 1; remove(); } });
    },
  };
  addDrawer(spec);
  return { panel, backdrop, state };
}

const touchAt = (x, y) => ({ touches: [{ clientX: x, clientY: y }], cancelable: true, preventDefault() {} });
function swipe(points) {
  listeners.touchstart(touchAt(...points[0]));
  for (const point of points.slice(1)) listeners.touchmove(touchAt(...point));
  listeners.touchend({ touches: [] });
}
const path = (x, from, to, step) => {
  const out = [];
  for (let y = from; step < 0 ? y >= to : y <= to; y += step) out.push([x, y]);
  return out;
};

test('bottom edge: a swipe up opens and follows the finger; turning back closes', () => {
  const sheet = drawerOn('bottom', 400);
  // Mid-gesture the sheet sits where the finger is: 400 tall, finger 150 px up from its start.
  listeners.touchstart(touchAt(200, 834));
  for (const point of path(200, 834, 684, -10).slice(1)) listeners.touchmove(touchAt(...point));
  assert.equal(sheet.state.opened, 1);
  assert.equal(sheet.panel.style.transform, 'translateY(250px)');
  assert.ok(Number(sheet.backdrop.style.opacity) > 0.3 && Number(sheet.backdrop.style.opacity) < 0.4);
  listeners.touchend({ touches: [] });
  // Still moving up on release: it stays open and hands the slide back to the stylesheet.
  assert.equal(sheet.state.open, true);
  assert.equal(sheet.panel.style.transform, '');

  // Once open it handles its own touches: a swipe anywhere leaves it alone.
  swipe(path(200, 300, 600, 20));
  assert.equal(sheet.state.open, true);
  sheet.state.open = false;

  // Up, then back down before release: it closes.
  swipe([...path(200, 834, 634, -10), ...path(200, 634, 760, 10)]);
  assert.equal(sheet.state.opened, 2);
  assert.equal(sheet.state.open, false);
  assert.equal(sheet.state.closed, 1);

  // From mid-screen, sideways from the lower edge, downward, or while disabled: nothing opens.
  swipe(path(200, 500, 300, -10));
  swipe([[150, 834], [180, 832], [220, 830], [260, 829]]);
  swipe([[200, 820], [200, 834], [200, 843]]);
  sheet.state.enabled = false;
  swipe(path(200, 834, 634, -10));
  assert.equal(sheet.state.opened, 2);
});

test('flatter than 45 degrees moves only the drawer, however the finger turns; steeper moves none', () => {
  const left = drawerOn('left', 280);
  const claimed = [];
  const at = (x, y) => ({ ...touchAt(x, y), preventDefault() { claimed.push([x, y]); } });
  listeners.touchstart(at(5, 300));
  listeners.touchmove(at(45, 335));
  assert.equal(left.state.opened, 1);
  // Then straight down: still claimed, so the page does not scroll.
  for (let y = 360; y < 600; y += 40) listeners.touchmove(at(60, y));
  assert.equal(claimed.length, 7);
  listeners.touchend({ touches: [] });
  left.state.open = false;
  claimed.length = 0;
  listeners.touchstart(at(5, 300));
  for (const [x, y] of [[40, 340], [120, 345], [200, 350]]) listeners.touchmove(at(x, y));
  listeners.touchend({ touches: [] });
  assert.equal(left.state.opened, 1);
  assert.deepEqual(claimed, [], 'a steeper swipe is left to scroll to its end');
  left.state.enabled = false;
});

test('left edge still opens sideways, and a corner start goes the way the finger travels', () => {
  const left = drawerOn('left', 280);
  const sheet = drawerOn('bottom', 400);
  swipe([[5, 400], [25, 401], [60, 402], [120, 403], [180, 404]]);
  assert.equal(left.state.opened, 1);
  assert.equal(left.state.open, true);
  left.state.open = false;
  // Bottom-left corner, straight up: the bottom drawer.
  swipe(path(10, 834, 634, -10));
  assert.equal(sheet.state.opened, 1);
  assert.equal(left.state.opened, 1);
  sheet.state.open = false;
  // Bottom-left corner, sideways: the left drawer.
  swipe([[10, 834], [40, 833], [90, 832], [150, 831]]);
  assert.equal(left.state.opened, 2);
});

test('an open left drawer with a list above: a swipe in from the edge goes back once, elsewhere it does not', () => {
  const panel = { offsetHeight: 800, offsetWidth: 280, style: {} };
  const state = { back: 0, closed: 0, can: true };
  const remove = addDrawer({ side: 'left', panel, close: () => { state.closed += 1; }, canBack: () => state.can, back: () => { state.back += 1; } });
  const right = (from, to) => { const out = []; for (let x = from; x <= to; x += 10) out.push([x, 300]); return out; };
  swipe(right(5, 200));
  assert.deepEqual([state.back, state.closed, panel.style.transform], [1, 0, undefined], 'the drawer itself stays put');
  swipe(right(5, 40));
  swipe(right(120, 260));
  swipe(path(10, 300, 500, 10));
  state.can = false;
  swipe(right(5, 200));
  assert.equal(state.back, 1, 'too short, not from the edge, up and down, or nothing above');
  swipe(right(5, 200).reverse());
  assert.equal(state.closed, 1, 'a swipe toward the edge still closes it');
  remove();
});
