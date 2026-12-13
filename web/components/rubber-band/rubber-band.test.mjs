import test from 'node:test';
import assert from 'node:assert/strict';
import { isTouchpadWheel } from './rubber-band.js';

test('mouse wheel notches are not touchpad scrolls', () => {
  assert.equal(isTouchpadWheel({ deltaMode: 1, deltaY: 3 }), false);
  assert.equal(isTouchpadWheel({ deltaMode: 0, deltaY: 100, wheelDeltaY: -120 }), false);
  assert.equal(isTouchpadWheel({ deltaMode: 0, deltaY: 200, wheelDeltaY: -240 }), false);
});

test('fine pixel steps are touchpad scrolls', () => {
  assert.equal(isTouchpadWheel({ deltaMode: 0, deltaY: 4, wheelDeltaY: -12 }), true);
  assert.equal(isTouchpadWheel({ deltaMode: 0, deltaY: 4 }), true);
});
