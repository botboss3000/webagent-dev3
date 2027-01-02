import test from 'node:test';
import assert from 'node:assert/strict';
import {modesFor, usesOwn, withOwnMode} from './own-levels-rules.js';

test('signing in offers only Off in the own browser', () => {
  assert.deepEqual(modesFor('browser_sign_in').map(([mode]) => mode), ['off']);
  assert.deepEqual(modesFor('browser_input').map(([mode]) => mode), ['allow', 'require_approval', 'off']);
});

test('a choice saves own_<tool>, the default removes it, and the policy passed in is unchanged', () => {
  const policy = {tool_permissions: {browser_read: 'allow'}};
  const set = withOwnMode(policy, 'browser_input', 'off');
  assert.equal(set.tool_permissions.own_browser_input, 'off');
  assert.equal(set.tool_permissions.browser_read, 'allow');
  assert.equal(policy.tool_permissions.own_browser_input, undefined);
  assert.equal(withOwnMode(set, 'browser_input', '').tool_permissions.own_browser_input, undefined);
});

test('the rows show only under Own or Both', () => {
  assert.deepEqual(['server', 'own', 'both', 'own_server', 'page_server', undefined].map(usesOwn), [false, true, true, true, false, false]);
});
