import test from 'node:test';
import assert from 'node:assert/strict';
import {clickGate, routeAllowed, CLICK_WINDOW_MS} from './artifact-element.js';

test('a request counts as clicked only after focus moved into the frame', () => {
  let now = 1_000;
  const gate = clickGate(() => now);
  assert.equal(gate.take(), false);
  gate.focusIn();
  now += 100;
  assert.equal(gate.take(), true);
});

test('one focus move covers one request', () => {
  let now = 1_000;
  const gate = clickGate(() => now);
  gate.focusIn();
  assert.equal(gate.take(), true);
  assert.equal(gate.take(), false);
});

test('a focus move older than the click window no longer counts', () => {
  let now = 1_000;
  const gate = clickGate(() => now);
  gate.focusIn();
  now += CLICK_WINDOW_MS;
  assert.equal(gate.take(), false);
});

test('elements open only this chat or allow-listed routes', () => {
  const sid = '00000000-0000-0000-0000-000000000001';
  assert.equal(routeAllowed('/app?session_id=' + sid, [], sid), true);
  assert.equal(routeAllowed('/app?page=models', ['/app?page=models'], sid), true);
  assert.equal(routeAllowed('/app?page=models&tab=a', ['/app?page=models'], sid), true);
  assert.equal(routeAllowed('/app?page=modelsX', ['/app?page=models'], sid), false);
  assert.equal(routeAllowed('/agent/helper/abilities', ['/agent/'], sid), true);
  assert.equal(routeAllowed('/agents/helper', ['/agent/'], sid), false);
  assert.equal(routeAllowed('//evil.example/app', ['/app'], sid), false);
  assert.equal(routeAllowed('https://evil.example/', ['/app'], sid), false);
});
