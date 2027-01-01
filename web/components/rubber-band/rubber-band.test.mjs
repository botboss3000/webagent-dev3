import test from 'node:test';
import assert from 'node:assert/strict';
import { isTouchpadWheel, overscroll } from './rubber-band.js';

test('mouse wheel notches are not touchpad scrolls', () => {
  assert.equal(isTouchpadWheel({ deltaMode: 1, deltaY: 3 }), false);
  assert.equal(isTouchpadWheel({ deltaMode: 0, deltaY: 100, wheelDeltaY: -120 }), false);
  assert.equal(isTouchpadWheel({ deltaMode: 0, deltaY: 200, wheelDeltaY: -240 }), false);
});

test('fine pixel steps are touchpad scrolls', () => {
  assert.equal(isTouchpadWheel({ deltaMode: 0, deltaY: 4, wheelDeltaY: -12 }), true);
  assert.equal(isTouchpadWheel({ deltaMode: 0, deltaY: 4 }), true);
});

test('a move claimed by another swipe does not stretch the content', () => {
  const listeners = {};
  globalThis.Element ??= class {};
  const scroller = { scrollTop: 0, scrollHeight: 100, clientHeight: 100, style: {}, addEventListener: (type, fn) => { listeners[type] = fn; }, removeEventListener() {} };
  const before = globalThis.fetch;
  globalThis.fetch = () => Promise.reject(new Error('offline'));
  const pull = overscroll(scroller);
  const at = (y, defaultPrevented = false) => ({ touches: [{ clientX: 0, clientY: y }], target: null, cancelable: true, defaultPrevented, preventDefault() {} });
  listeners.touchstart(at(10));
  listeners.touchmove(at(60, true));
  listeners.touchmove(at(120));
  assert.equal(scroller.style.transform || '', '');
  listeners.touchstart(at(10));
  listeners.touchmove(at(60));
  assert.match(scroller.style.transform, /translateY/);
  pull.destroy();
  globalThis.fetch = before;
});
