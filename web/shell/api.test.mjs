import test from 'node:test';
import assert from 'node:assert/strict';

// A fetch stub: /auth/me answers from `tokens` in turn, writes answer from `writes` in turn.
function stub(tokens, writes) {
  const calls = [];
  globalThis.window = { addEventListener() {} };
  globalThis.fetch = async (url, options = {}) => {
    calls.push({ url, token: options.headers?.['x-csrf-token'] });
    if (url === '/api/v3/auth/me') {
      const next = tokens.shift();
      if (next instanceof Error) throw next;
      return { ok: true, status: 200, json: async () => ({ csrf_token: next }) };
    }
    const status = writes.shift() ?? 200;
    return { ok: status < 400, status, headers: { get: () => (status === 502 ? 'text/html' : 'application/json') }, json: async () => (status < 400 ? { ok: true } : { error: 'refused' }) };
  };
  return calls;
}

test('a failed token read is not cached, and a 403 write rereads the token and retries once', async () => {
  const calls = stub([new Error('offline'), 'fresh'], [403, 200]);
  const { api } = await import('./api.js?case=' + Date.now());
  assert.deepEqual(await api('/x', 'POST', {}), { ok: true });
  const writes = calls.filter((call) => call.url === '/api/v3/x');
  assert.deepEqual(writes.map((call) => call.token), ['', 'fresh']);
});

test('a second 403 is reported, not retried again', async () => {
  const calls = stub(['a', 'b'], [403, 403]);
  const { api } = await import('./api.js?case=' + Date.now() + 'b');
  await assert.rejects(api('/x', 'POST', {}), (error) => error.status === 403);
  assert.equal(calls.filter((call) => call.url === '/api/v3/x').length, 2);
});

test('GET sends no token and is not retried', async () => {
  const calls = stub([], [403]);
  const { api } = await import('./api.js?case=' + Date.now() + 'c');
  await assert.rejects(api('/x'), (error) => error.status === 403);
  assert.equal(calls.length, 1);
});

test('a read waits out the 502 of a release and a write does not repeat it', async (t) => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const calls = stub(['a'], [502, 502, 200, 502]);
  const { api } = await import('./api.js?case=' + Date.now() + 'd');
  const read = api('/x');
  for (let n = 0; n < 5; n += 1) { await new Promise((resolve) => setImmediate(resolve)); t.mock.timers.tick(1000); }
  assert.deepEqual(await read, { ok: true });
  assert.equal(calls.length, 3);
  await assert.rejects(api('/x', 'POST', {}), (error) => error.status === 502);
  assert.equal(calls.filter((call) => call.url === '/api/v3/x').length, 4);
});
