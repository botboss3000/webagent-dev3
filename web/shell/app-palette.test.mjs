import test from 'node:test';
import assert from 'node:assert/strict';
import { coloursOf, contrast, paletteOf } from './app-palette.js';

const rgb = (hex) => [1, 3, 5].map((at) => parseInt(hex.slice(at, at + 2), 16));

test('the card fill and theme accent name the app colours; tones and null name none', () => {
  const colours = coloursOf({ surface: { fill: { light: '#ffffff', dark: 'elev' } }, theme: { colour: null }, appearance: { theme: { base: null, accent: null } } });
  assert.deepEqual(colours, { light: { panel: '#ffffff', accent: null }, dark: { panel: null, accent: null } });
  assert.deepEqual(paletteOf(colours.dark, 'dark'), {}, 'nothing named, the app keeps its own');
  assert.equal(paletteOf(colours.light, 'light')['--bg-0'], '#f5f5f5', 'the default agent keeps the app page');
});

test('a theme base wins over the card fill, in the app\'s own order', () => {
  const config = { surface: { fill: '#111111' }, theme: { colour: { light: '#222222', dark: '#222222' }, brand: '#333333' }, appearance: { theme: { base: { light: '#444444' }, accent: null } } };
  assert.deepEqual(coloursOf(config), { light: { panel: '#444444', accent: '#333333' }, dark: { panel: '#222222', accent: '#333333' } });
});

test('text, accents and accent fills read on every sample agent, in both themes', () => {
  const samples = [
    ['light', '#ffe2d3', '#e8553e'], ['dark', '#2b1a12', '#ff7a5c'], ['light', '#ebe5ff', '#5b3fd1'], ['dark', '#1a1430', '#8b7ae0'],
    ['light', '#fff0b3', '#27235f'], ['dark', '#0b2422', '#3cc1ba'], ['light', '#ffffff', '#fff066'], ['light', '#101828', '#101828'],
  ];
  for (const [mode, panel, accent] of samples) {
    const out = paletteOf({ panel, accent }, mode);
    const label = `${mode} ${panel} ${accent}`;
    assert.equal(out['--bg-elev'], panel, label);
    assert.ok(contrast(rgb(out['--fg-1']), rgb(out['--bg-0'])) >= 7, `${label}: text`);
    assert.ok(contrast(rgb(out['--brand']), rgb(out['--bg-0'])) >= 3, `${label}: accent`);
    assert.ok(contrast(rgb(out['--on-accent']), rgb(out['--brand'])) >= 4.5, `${label}: text on accent`);
  }
});
