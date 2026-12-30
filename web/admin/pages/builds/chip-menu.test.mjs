import test from 'node:test';
import assert from 'node:assert/strict';
import {HOLD_MS, SLOP_PX, drifted, isMenuKey, moved} from './chip-menu.js';

// chip-menu.js imports the shared Popover, which touches the document only when a panel opens.
test('the Menu key and Shift+F10 ask for the context menu, other keys do not', () => {
  assert.equal(isMenuKey({key: 'ContextMenu'}), true);
  assert.equal(isMenuKey({key: 'F10', shiftKey: true}), true);
  assert.equal(isMenuKey({key: 'F10'}), false);
  assert.equal(isMenuKey({key: 'F10', shiftKey: true, ctrlKey: true}), false);
  assert.equal(isMenuKey({key: 'Enter', shiftKey: true}), false);
  assert.equal(isMenuKey({key: 'm'}), false);
});

test('a long press is half a second and a finger may drift only a little', () => {
  assert.equal(HOLD_MS, 500);
  assert.equal(drifted({x: 10, y: 10}, {x: 10 + SLOP_PX, y: 10}), false);
  assert.equal(drifted({x: 10, y: 10}, {x: 10 + SLOP_PX + 1, y: 10}), true);
  assert.equal(drifted({x: 0, y: 0}, {x: 6, y: 6}), true);
});

test('a scroll closes the panel only when the chip moved away', () => {
  const at = {left: 100, top: 200};
  assert.equal(moved(at, {left: 100, top: 200}), false);
  assert.equal(moved(at, {left: 102, top: 201}), false);
  assert.equal(moved(at, {left: 100, top: 160}), true);
  assert.equal(moved(at, {left: 40, top: 200}), true);
});
