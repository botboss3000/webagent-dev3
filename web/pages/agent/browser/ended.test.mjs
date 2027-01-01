import assert from 'node:assert/strict';
import { test } from 'node:test';
import { endedText } from './ended.js';

test('each cause of a restart has its own true words', () => {
  assert.equal(endedText({ how: 'stuck', ms: 22_100, doing: 'draw', since: 23_900 }),
    'The website kept the browser busy and it gave no answer for 22 seconds; it was drawing the page for 24 seconds, so the browser was restarted.');
  assert.match(endedText({ how: 'stuck', ms: 21_000 }), /no answer for 21 seconds, so the browser was restarted/);
  assert.equal(endedText({ how: 'engine', text: 'RuntimeError:\n unreachable' }), 'The browser itself failed (RuntimeError: unreachable), so the browser was restarted.');
  assert.equal(endedText({ how: 'worker' }), 'The browser itself failed, so the browser was restarted.');
  assert.doesNotMatch(endedText({ how: 'engine', text: 'x' }), /website/);
});
