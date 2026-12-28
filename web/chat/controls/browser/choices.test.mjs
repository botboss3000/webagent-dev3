import test from 'node:test';
import assert from 'node:assert/strict';
import {choices, ownReadiness, summary} from './choices.js';

test('the row names the browser in use and marks an agent choice', () => {
  assert.equal(summary({browser: 'own', chosen_by: 'person'}), 'Own browser');
  assert.equal(summary({browser: 'server', chosen_by: 'agent', reason: 'x'}), 'Server browser (agent)');
  assert.equal(summary({browser: 'unknown', chosen_by: null}), 'Not chosen yet');
});

test("the person's choice is marked, and the agent's reason is shown on its option", () => {
  const person = choices({browser: 'own', chosen_by: 'person'});
  assert.deepEqual(person.map((c) => [c.id, c.selected]), [['server', false], ['own', true], ['agent', false]]);
  const agent = choices({browser: 'server', chosen_by: 'agent', reason: 'The site needs your sign-in'});
  assert.deepEqual(agent.map((c) => c.selected), [false, false, true]);
  assert.match(agent[2].note, /The site needs your sign-in/);
});

test('choosing Own with no browser online explains what to do', () => {
  assert.equal(ownReadiness([]).state, 'not_linked');
  assert.equal(ownReadiness([{online: false}]).state, 'offline');
  assert.equal(ownReadiness([{online: false}, {online: true}]), null);
});
