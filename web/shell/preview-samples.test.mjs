// The sample answers of the preview address (docs/page-previews.md) stay sample answers: API
// paths only, no request token, and every chat the lists name can be opened.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';

const { answers } = JSON.parse(await readFile(new URL('./preview-samples.json', import.meta.url), 'utf8'));

test('samples answer API paths without a request token or administrator rights', () => {
  for (const [path, answer] of Object.entries(answers)) {
    assert.match(path, /^\/api\/v3\/[^?]+$/);
    assert.equal(typeof answer, 'object', path);
  }
  assert.equal(answers['/api/v3/auth/me'].csrf_token, '');
  assert.equal(answers['/api/v3/auth/me'].is_admin, false);
});

test('every listed chat has its own answer and a listed agent', () => {
  for (const { messages = [], last_seq: last } of Object.values(answers)) {
    messages.forEach((message, index) => assert.equal(message.seq, index + 1));
    if (messages.length) assert.equal(last, messages.length);
  }
  const agents = answers['/api/v3/models/agents'].agents.map((agent) => agent.id);
  for (const list of ['/api/v3/sessions', '/api/v3/sessions/stats']) {
    for (const row of answers[list].sessions) {
      assert.equal(answers['/api/v3/sessions/' + row.id].session.id, row.id);
      assert.ok(agents.includes(row.agent_id));
    }
  }
});
