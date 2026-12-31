// The route rules behind the sidebar's agent navigation (agent-nav.js): which agent a route
// belongs to, and which link is the current page.
import test from 'node:test';
import assert from 'node:assert/strict';
import { agentOfRoute, onRoute } from './agent-nav.js';

const agents = [{ id: 'alpha' }, { id: 'two words' }];

test('a route belongs to an agent in the roster only', () => {
  assert.equal(agentOfRoute('/agents/alpha', agents), 'alpha');
  assert.equal(agentOfRoute('/agents/alpha/abilities', agents), 'alpha');
  assert.equal(agentOfRoute('/agents/alpha?x=1', agents), 'alpha');
  assert.equal(agentOfRoute('/agents/two%20words/dashboard', agents), 'two words');
  assert.equal(agentOfRoute('/agents/new', agents), '');
  assert.equal(agentOfRoute('/agents/gone/dashboard', agents), '');
  assert.equal(agentOfRoute('/agents/%E0%A4%A', agents), '');
  assert.equal(agentOfRoute('/sessions', agents), '');
});

test('a link is current on its own route; an agent link also on its pages', () => {
  assert.equal(onRoute('#/sessions', '/sessions', false), true);
  assert.equal(onRoute('#/agents/alpha', '/agents/alpha/abilities', true), true);
  assert.equal(onRoute('#/agents/alpha', '/agents/alpha/abilities', false), false);
  assert.equal(onRoute('#/agents/alpha', '/agents/alphabet', true), false);
  assert.equal(onRoute('#/admin/messages', '/admin/messages/c1', false), true);
  assert.equal(onRoute('#/notifications', '/notifications/c1', false), true);
  assert.equal(onRoute('', '/sessions', false), false);
});
