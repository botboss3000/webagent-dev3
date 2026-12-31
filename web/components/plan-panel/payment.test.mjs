// "Add credit" keeps the chat it was asked from, whichever address the chat stands at.
import test from 'node:test';
import assert from 'node:assert/strict';
import { planAddress } from './payment.js';

const from = (address) => { globalThis.location = new URL(address, 'https://app.example'); return planAddress(); };

test('the open chat goes along to the Plan row', () => {
  const kept = '/app?tab=account&billing=buy&session_id=chat-1';
  assert.equal(from('/agent/basil-ember/chat/chat-1'), kept);
  assert.equal(from('/app?session_id=chat-1'), kept);
  assert.equal(from('/agent/webagent/members?session_id=chat-1'), kept);
  for (const none of ['/app', '/agent/basil-ember', '/agent/basil-ember/abilities', '/app?session_id=a%2Fb']) {
    assert.equal(from(none), '/app?tab=account&billing=buy');
  }
});
