import test from 'node:test';
import assert from 'node:assert/strict';
import { agentRoute, readAgentPath, shownAddress } from './agent-address.js';

const names = { a1: 'basil-ember' };
const shown = (route, more = {}, href = 'https://app.example/app?main=%2Fsessions') =>
  shownAddress(href, { route, nameOf: (id) => names[id] || '', ...more });

test('an agent address names its chat, one conversation or a settings page', () => {
  assert.deepEqual(readAgentPath('/agent/basil-ember'), { name: 'basil-ember', page: '', session: '' });
  assert.deepEqual(readAgentPath('/agent/basil-ember/chat/2f-1'), { name: 'basil-ember', page: '', session: '2f-1' });
  assert.deepEqual(readAgentPath('/agent/basil-ember/abilities/'), { name: 'basil-ember', page: 'abilities', session: '' });
  assert.equal(agentRoute({ page: 'abilities' }, 'a1'), '/agents/a1/abilities');
  assert.equal(agentRoute({ page: '' }, 'a1'), '/chat');
});

test('anything else is no agent address', () => {
  for (const path of ['/app', '/agent', '/agent/', '/agent/ba.sil', '/agent/a/b/c', '/agent/a/chat/b/c', '/agent/a/chat/<x>', '/agents/a1/abilities', '/a/basil-ember']) {
    assert.equal(readAgentPath(path), null, path);
  }
});

test('the bar shows the agent address for its pages and /app for the rest', () => {
  assert.equal(shown('/agents/a1/abilities'), '/agent/basil-ember/abilities?main=%2Fsessions');
  assert.equal(shown('/agents/a1/abilities', { session: 's1' }), '/agent/basil-ember/abilities?main=%2Fsessions&session_id=s1');
  assert.equal(shown('/chat', { chatAgent: 'a1', session: 's1' }), '/agent/basil-ember/chat/s1?main=%2Fsessions');
  assert.equal(shown('/chat', { chatAgent: 'a1' }, 'https://app.example/agent/basil-ember/chat/s1?session_id=s1'), '/agent/basil-ember');
  assert.equal(shown('/sessions', { session: 's1' }, 'https://app.example/agent/basil-ember/abilities'), '/app?session_id=s1#/sessions');
  assert.equal(shown('/agents/new'), '/app?main=%2Fsessions#/agents/new');
});

test('an agent without a known name keeps an address that still opens it', () => {
  assert.equal(shown('/agents/gone/abilities'), '/app?main=%2Fsessions#/agents/gone/abilities');
  assert.equal(shown('/chat', { chatAgent: 'gone', session: 's1' }), '/app?main=%2Fsessions&session_id=s1#/chat');
});

test('what the bar shows reads back as the same place', () => {
  const back = readAgentPath(new URL(shown('/chat', { chatAgent: 'a1', session: 's1' }), 'https://app.example').pathname);
  assert.deepEqual(back, { name: 'basil-ember', page: '', session: 's1' });
});
