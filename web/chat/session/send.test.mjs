import test from 'node:test';
import assert from 'node:assert/strict';
import { sendWithRetry } from './send.js';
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
