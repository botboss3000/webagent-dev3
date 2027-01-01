// The pull-to-refresh gesture: only a touch that starts in the top band arms it, half a screen
// refreshes, most of a screen is the hard refresh, and a second finger or a page that already
// scrolled cancels it. Ported from the old pull-refresh test, which read the old app script;
// the web gesture has a fixed start band (no live settings poll), so those cases are not carried.
import test from 'node:test';
import assert from 'node:assert/strict';

class FakeElement {}
const listeners = {};
const nodes = {};
function node(id) {
  const classes = new Set();
  const attrs = {};
  return nodes[id] = {
    id, hidden: true, style: {}, textContent: '', attrs,
    setAttribute(name, value) { attrs[name] = value; },
    classList: { add: (c) => classes.add(c), remove: (c) => classes.delete(c), contains: (c) => classes.has(c) },
  };
}
for (const id of ['ptr-indicator', 'ptr-soft', 'ptr-hard', 'ptr-hint']) node(id);
const reloads = [];
globalThis.Element = FakeElement;
globalThis.window = {
  scrollY: 0, innerHeight: 1000,
  addEventListener: (type, fn) => { listeners['window:' + type] = fn; },
  removeEventListener: (type) => { delete listeners['window:' + type]; },
};
globalThis.document = {
  scrollingElement: null,
  getElementById: (id) => nodes[id],
  addEventListener: (type, fn) => { listeners[type] = fn; },
  removeEventListener: (type) => { delete listeners[type]; },
};
globalThis.location = { reload: () => reloads.push('reload'), href: 'http://x/app', replace: () => {} };

const { installPullToRefresh } = await import('./refresh.js');
const stop = installPullToRefresh();
const indicator = nodes['ptr-indicator'];
const hint = nodes['ptr-hint'];

const touch = (y) => ({ touches: [{ clientY: y }], target: new FakeElement(), cancelable: true, preventDefault() { this.prevented = true; }, stopPropagation() { this.stopped = true; } });
function pull(from, distance, { end = false } = {}) {
  listeners.touchstart(touch(from));
  const move = touch(from + distance);
  listeners['window:touchmove'](move);
  const result = { armed: !indicator.hidden, hint: hint.textContent, prevented: !!move.prevented, stopped: !!move.stopped };
  if (end) listeners.touchend(); else listeners.touchcancel();
  return result;
}

test('only a touch starting in the top 40px band arms the pull', () => {
  assert.equal(pull(30, 60).armed, true);
  assert.equal(pull(40, 60).armed, true);
  const low = pull(41, 60);
  assert.equal(low.armed, false);
  assert.equal(low.prevented, false, 'a pull below the band keeps scrolling the page');
});

test('an armed pull owns the move: it is cancelled and hidden from page scripts', () => {
  const armed = pull(10, 60);
  assert.equal(armed.prevented, true);
  assert.equal(armed.stopped, true);
});

test('a swipe flatter than 45 degrees is left to the page; a steeper one is a pull to its end', () => {
  const at = (x, y) => { const event = touch(y); event.touches[0].clientX = x; return event; };
  const drag = (...points) => points.map(([x, y], index) => {
    const event = at(x, y);
    listeners[index ? 'window:touchmove' : 'touchstart'](event);
    return !!event.stopped;
  }).slice(1);
  assert.deepEqual(drag([5, 10], [25, 20], [60, 90]), [false, false]);
  assert.equal(indicator.hidden, true);
  listeners.touchend();
  assert.deepEqual(drag([5, 10], [15, 30], [90, 60]), [true, true]);
  listeners.touchcancel();
});

test('the hint names the stage: pull, release to refresh, hard refresh', () => {
  assert.equal(pull(10, 200).hint, 'PULL TO REFRESH');
  assert.equal(pull(10, 500).hint, 'RELEASE TO REFRESH');
  assert.equal(pull(10, 850).hint, 'HARD REFRESH');
  assert.equal(nodes['ptr-hard'].style.display, '', 'the hard arc shows at the hard stage');
});

test('a page that already scrolled, or a second finger, cancels the gesture', () => {
  globalThis.window.scrollY = 6;
  assert.equal(pull(10, 60).armed, false);
  globalThis.window.scrollY = 0;
  listeners.touchstart(touch(10));
  listeners['window:touchmove']({ touches: [{ clientY: 70 }, { clientY: 90 }], cancelable: true, preventDefault() {}, stopPropagation() {} });
  assert.equal(indicator.hidden, true, 'a pinch hides the indicator');
  listeners.touchend();
  assert.deepEqual(reloads, [], 'and does not refresh');
});

test('releasing short of the threshold does nothing; releasing past half a screen reloads', async () => {
  pull(10, 200, { end: true });
  await new Promise((resolve) => setTimeout(resolve, 200));
  assert.deepEqual(reloads, []);
  pull(10, 520, { end: true });
  assert.equal(hint.textContent, 'REFRESHING');
  await new Promise((resolve) => setTimeout(resolve, 200));
  assert.deepEqual(reloads, ['reload']);
  // The indicator now shows loading, so a new gesture cannot arm until the page goes away.
  listeners.touchstart(touch(10));
  listeners['window:touchmove'](touch(200));
  assert.equal(hint.textContent, 'REFRESHING', 'the loading state is not replaced by a new pull');
  assert.equal(indicator.classList.contains('loading'), true);
});

test('the teardown stops listening', () => {
  stop();
  assert.equal(listeners.touchstart, undefined);
  assert.equal(listeners['window:touchmove'], undefined);
});
