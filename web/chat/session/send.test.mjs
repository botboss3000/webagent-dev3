import test from 'node:test';
import assert from 'node:assert/strict';
import { sendWithRetry, postMessage } from './send.js';
import { createAccess } from './access.js';
import { createKeys } from './keys.js';

test('a transient failure is retried, a refusal is not', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  let calls = 0;
  const run = sendWithRetry(async () => { if (++calls < 3) throw Object.assign(new Error('down'), { status: 503 }); return 'ok'; });
  for (let i = 0; i < 3; i++) { await Promise.resolve(); t.mock.timers.tick(10000); await Promise.resolve(); }
  assert.equal(await run, 'ok');
  assert.equal(calls, 3);
  await assert.rejects(sendWithRetry(async () => { throw Object.assign(new Error('no'), { status: 403 }); }), /no/);
});

test('a key is stable until forgotten', () => {
  const { keyId, forgetKey } = createKeys();
  const first = keyId('send:1');
  assert.equal(keyId('send:1'), first);
  forgetKey('send:1');
  assert.notEqual(keyId('send:1'), first);
});

test('a joined staff member replies through operator-replies; others send ordinary messages (#431)', async () => {
  const calls = [];
  const client = { send: async (...a) => calls.push(['send', ...a]), operatorReply: async (...a) => calls.push(['operator', ...a]) };
  const composer = { querySelector: () => null, querySelectorAll: () => [] };
  const access = createAccess(composer, {});
  const body = { text: 'hi', attachment_ids: [], client_message_id: 'c1' };
  await postMessage(client, access, 's1', body);
  access.update({ access: { operator_reply: false } });
  await postMessage(client, access, 's1', body);
  access.update({ access: { operator_reply: true } });
  await postMessage(client, access, 's1', body);
  assert.deepEqual(calls, [['send', 's1', body], ['send', 's1', body], ['operator', 's1', { text: 'hi', client_message_id: 'c1' }]]);
  await assert.rejects(postMessage(client, access, 's1', { ...body, attachment_ids: ['a'] }), /text only/);
  // A final refusal: sendWithRetry does not retry it.
  let tries = 0;
  await assert.rejects(sendWithRetry(() => { tries++; return postMessage(client, access, 's1', { ...body, attachment_ids: ['a'] }); }), (e) => e.status === 400);
  assert.equal(tries, 1);
  assert.equal(calls.length, 3);
});
