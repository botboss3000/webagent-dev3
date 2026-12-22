import test from 'node:test';
import assert from 'node:assert/strict';
import {inkOn, overlayLook} from './look.js';

test("an agent's saved colours and name are used", () => {
  const look = overlayLook({name: 'Nova', color: '#0a7d55', accent: {light: '#aa0000', dark: '#ff5555'},
    background: {light: '#ffffff', dark: '#101010'}, theme: 'light'});
  assert.deepEqual(look, {name: 'Nova', initial: 'N', accent: '#aa0000', onAccent: '#ffffff', background: '#ffffff', ink: '#000000'});
  assert.equal(overlayLook({name: 'Nova', color: '#0a7d55', accent: null}).accent, '#0a7d55');
});

test('a missing or unusable look keeps the extension colours', () => {
  for (const look of [null, undefined, {}, {name: ' ', color: 'red;background:url(x)', accent: 'inset', background: 7}]) {
    assert.deepEqual(overlayLook(look), {name: 'WebAgent', initial: 'W', accent: '#7c5cff', onAccent: inkOn('#7c5cff'), background: '#1f1d2b', ink: '#ffffff'});
  }
});

test('text on every colour has at least 4.5:1 contrast', () => {
  const lum = hex => hex.slice(1).match(/../g).map(p => parseInt(p, 16) / 255)
    .map(v => v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4).reduce((sum, v, i) => sum + v * [0.2126, 0.7152, 0.0722][i], 0);
  for (let i = 0; i < 4096; i += 7) {
    const hex = '#' + [...i.toString(16).padStart(3, '0')].map(c => c + c).join('');
    const [a, b] = [lum(hex), lum(inkOn(hex))].sort((x, y) => y - x);
    assert.ok((a + 0.05) / (b + 0.05) >= 4.5, hex);
  }
});
