import test from 'node:test';
import assert from 'node:assert/strict';
import { legacyRoute, startHash } from './legacy-url.js';

const at = (query) => legacyRoute('https://dev.webagent.live/app' + query);

test('old tab links map to the new routes', () => {
  assert.equal(at(''), null);
  assert.equal(at('?tab=builds&job_id=1').hash, '#/admin/builds');
  assert.equal(at('?tab=account&billing=done').hash, '#/account');
  assert.equal(at('?tab=profile&billing=done').hash, '#/account');
  assert.equal(at('?tab=automation').hash, '#/automations');
  assert.equal(at('?tab=app&appView=models').hash, '#/admin/model-catalog');
  assert.equal(at('?tab=app&appView=files').hash, '#/admin/file-manager');
  assert.equal(at('?tab=agents&agent=shared_default&agentView=model').hash, '#/agents/shared_default/agent-models');
  assert.equal(at('?tab=agents&agent=shared_default&agentView=abilities').hash, '#/agents/shared_default/abilities');
  assert.equal(at('?tab=agents&agentScope=sessions').hash, '#/sessions');
  assert.equal(at('?tab=agents&agentView=create').hash, '#/agents/new');
  assert.equal(at('?tab=components').hash, '#/admin/components');
  assert.equal(at('?tab=unknown').hash, '');
});

test('a session id is carried, a malformed id is dropped', () => {
  assert.deepEqual(at('?session_id=24e7e508-ff12-4dd1-94a6-55e586897b46'), { hash: '', sessionId: '24e7e508-ff12-4dd1-94a6-55e586897b46' });
  assert.equal(at('?session_id=../x').sessionId, '');
});

test('an old invitation link opens the join page on a phone and on a computer', () => {
  assert.deepEqual(at('?chat_invite=T'), { hash: '#/join/T', sessionId: '' });
  assert.equal(at('?chat_invite=a%2Fb&tab=builds&session_id=24e7e508-ff12-4dd1-94a6-55e586897b46').hash, '#/join/a%2Fb');
  for (const narrow of [true, false]) assert.equal(startHash({ legacy: at('?chat_invite=T'), hash: '#/chat', narrow }), '#/join/T');
});

test('the first page: a phone link with a session opens its chat, desktop shows the list beside the column', () => {
  const sid = '24e7e508-ff12-4dd1-94a6-55e586897b46';
  const start = (query, hash, narrow) => startHash({ legacy: at(query), hash, narrow });
  // Phone, a session id and no page named: the chat page, not the list.
  assert.equal(start('?session_id=' + sid, '', true), '#/chat');
  assert.equal(start('?session_id=' + sid, '#', true), '#/chat');
  assert.equal(start('?session_id=' + sid, '#/chat', true), '#/chat');
  // Phone, a session id and another page: that page; the chat is one tap away.
  assert.equal(start('?tab=builds&session_id=' + sid, '', true), '#/admin/builds');
  assert.equal(start('?session_id=' + sid, '#/wiki', true), '#/wiki');
  // Desktop: #/chat is the list (the column holds the chat); a session id keeps the list.
  assert.equal(start('', '#/chat', false), '#/sessions');
  assert.equal(start('?session_id=' + sid, '#/chat', false), '#/sessions');
  assert.equal(start('?session_id=' + sid, '', false), '#/sessions');
  assert.equal(start('?tab=builds&session_id=' + sid, '', false), '#/admin/builds');
  // No session id: as before.
  assert.equal(start('', '', true), '#/sessions');
  assert.equal(start('', '#/wiki', false), '#/wiki');
  assert.equal(start('', '#/chat', true), '#/chat');
  assert.equal(start('?session_id=../x', '', true), '#/sessions', 'a malformed id opens nothing');
});

test('the old Host Admin address opens the Builds page, which holds it now', () => {
  assert.equal(at('?tab=host-admin').hash, '#/admin/builds');
});

test('the former Identity sections and moved pages open the pages that hold them now', () => {
  const agent = '?tab=agents&agent=shared_default&agentView=';
  assert.equal(at(agent + 'identity&identitySection=member-access').hash, '#/agents/shared_default/members');
  assert.equal(at(agent + 'identity&identitySection=chat-modes').hash, '#/agents/shared_default/agent-models');
  assert.equal(at(agent + 'identity&identitySection=profile').hash, '#/agents/shared_default/dashboard');
  assert.equal(at(agent + 'identity&identitySection=shared-conversations').hash, '#/agents/shared_default/connections');
  assert.equal(at(agent + 'identity&identitySection=website-chat-widget').hash, '#/agents/shared_default/embedding');
  assert.equal(at(agent + 'identity&identitySection=instructions').hash, '#/agents/shared_default/abilities');
  // An unknown section, or none: Identity's main part, the Chat Designer.
  assert.equal(at(agent + 'identity&identitySection=nope').hash, '#/agents/shared_default/chat-designer');
  assert.equal(at(agent + 'identity').hash, '#/agents/shared_default/chat-designer');
  assert.equal(at(agent + 'guest-archive').hash, '#/agents/shared_default/members');
  assert.equal(at(agent + 'members').hash, '#/agents/shared_default/members');
  // The Config directory is gone: the agent's landing page opens.
  assert.equal(at(agent + 'config').hash, '#/agents/shared_default');
  assert.equal(at('?tab=agents&agent=shared_default').hash, '#/agents/shared_default');
  assert.equal(at(agent + 'constructor').hash, '#/agents/shared_default/constructor');
});
