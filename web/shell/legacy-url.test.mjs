import test from 'node:test';
import assert from 'node:assert/strict';
import { legacyRoute } from './legacy-url.js';

const at = (query) => legacyRoute('https://dev.webagent.live/app' + query);

test('old tab links map to the new routes', () => {
  assert.equal(at(''), null);
  assert.equal(at('?tab=builds&job_id=1').hash, '#/admin/builds');
  assert.equal(at('?tab=app&appView=models').hash, '#/admin/model-catalog');
  assert.equal(at('?tab=app&appView=files').hash, '#/admin/file-manager');
  assert.equal(at('?tab=agents&agent=shared_default&agentView=model').hash, '#/agents/shared_default/agent-models');
  assert.equal(at('?tab=agents&agent=shared_default&agentView=abilities').hash, '#/agents/shared_default/abilities');
  assert.equal(at('?tab=agents&agentScope=sessions').hash, '#/sessions');
  assert.equal(at('?tab=agents&agentView=create').hash, '#/agents/new');
  assert.equal(at('?tab=unknown').hash, '');
});

test('a session id and an invitation are carried, a malformed id is dropped', () => {
  assert.deepEqual(at('?session_id=24e7e508-ff12-4dd1-94a6-55e586897b46'), { hash: '', sessionId: '24e7e508-ff12-4dd1-94a6-55e586897b46', invite: '' });
  assert.equal(at('?session_id=../x').sessionId, '');
  assert.equal(at('?chat_invite=tok').invite, 'tok');
});
