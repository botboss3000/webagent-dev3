// The colour picker's pure conversions: hex reading and the round trip through hue, saturation, value.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readHex, hexToHsv, hsvToHex } from './colour-picker.js';

test('readHex accepts three or six digits, with or without #, and refuses the rest', () => {
  assert.equal(readHex('#abc'), '#AABBCC');
  assert.equal(readHex(' 12ab9f '), '#12AB9F');
  for (const bad of ['', 'red', '#12345', '#GGGGGG', null]) assert.equal(readHex(bad), '');
});

test('hex to hue, saturation and value and back is the same colour', () => {
  for (const hex of ['#FF0000', '#00FF00', '#0000FF', '#123456', '#FFFFFF', '#000000', '#7F7F7F', '#C0FFEE']) {
    assert.equal(hsvToHex(hexToHsv(hex)), hex);
  }
  assert.deepEqual(hexToHsv('#FF0000'), {h: 0, s: 1, v: 1});
});

test('a grey keeps the hue it had, and black keeps the saturation too', () => {
  assert.equal(hexToHsv('#808080', {h: 200, s: 0.5}).h, 200);
  assert.deepEqual(hexToHsv('#000000', {h: 120, s: 0.7}), {h: 120, s: 0.7, v: 0});
});
