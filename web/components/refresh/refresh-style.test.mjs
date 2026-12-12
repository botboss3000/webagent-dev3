// The pull-to-refresh indicator paints only the spinner: no gradient or backdrop behind it,
// which on a phone showed as a grey-black bar over the dark panel corners.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const CSS = path.join(path.dirname(fileURLToPath(import.meta.url)), 'refresh.css');

test('pull indicator has no background', async () => {
  const css = await readFile(CSS, 'utf8');
  const block = css.match(/#ptr-indicator\s*\{([^}]*)\}/);
  assert.ok(block, '#ptr-indicator rule exists');
  assert.doesNotMatch(block[1], /background|gradient/);
});
