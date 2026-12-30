// The Automations page tells the agent's manager that Automation is off before the form is filled in.
import test from 'node:test';
import assert from 'node:assert/strict';
import {automationOff} from './off-notice.js';

test('a manager sees where to switch Automation on', () => {
  const notice = automationOff('agent one', true, [{id: 'automation', visibility: 'off'}]);
  assert.deepEqual(notice, {
    text: 'Automation is switched off for this agent.',
    link: 'Switch it on in the agent\u2019s Abilities page',
    href: '/app?tab=agents&agent=agent%20one&agentView=abilities',
  });
  assert.equal(automationOff('a', true, [{id: 'automation', visibility: 'loaded'}]), null);
  assert.equal(automationOff('a', true, [{id: 'web_access', visibility: 'off'}]), null);
  assert.equal(automationOff('a', false, [{id: 'automation', visibility: 'off'}]), null);
});
