import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { motionFrom } from './motion.js';

test('the settings give the durations and a curve that never overshoots', () => {
  assert.deepEqual(motionFrom({ speed_ms: 250, closing_faster_percent: 20, start_percent: 0, stop_percent: 90 }),
    { openMs: 250, closeMs: 200, easing: 'cubic-bezier(0.1, 0.9, 0.325, 1)' });
  assert.deepEqual(motionFrom({ speed_ms: 400, closing_faster_percent: 0, start_percent: 100, stop_percent: 0 }),
    { openMs: 400, closeMs: 400, easing: 'cubic-bezier(0.6, 0, 1, 1)' });
});

test('a missing or impossible value keeps its default', () => {
  assert.deepEqual(motionFrom({ speed_ms: -5, closing_faster_percent: 150, start_percent: 'x' }), motionFrom({}));
  assert.deepEqual(motionFrom(null), motionFrom({}));
});

test('the styles start from the same motion as the script', async () => {
  const { openMs, closeMs, easing } = motionFrom({});
  const tokens = await readFile(new URL('../../shell/tokens.css', import.meta.url), 'utf8');
  for (const line of [`--motion-open: ${openMs}ms;`, `--motion-close: ${closeMs}ms;`, `--motion-ease: ${easing};`]) assert.ok(tokens.includes(line), line);
});
