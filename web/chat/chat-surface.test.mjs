// The chat surface turns off Android Chrome's tap highlight, so touching the pass-through header
// (or anything else in the chat) never flashes a shaded bar.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';

const CSS = path.join(path.dirname(fileURLToPath(import.meta.url)), 'chat.css');

test('chat surface sets a transparent tap highlight', async () => {
  const css = await readFile(CSS, 'utf8');
  const block = css.match(/\.chat-surface\s*\{([^}]*)\}/);
  assert.ok(block, '.chat-surface rule exists');
  assert.match(block[1], /-webkit-tap-highlight-color:\s*transparent/);
});
