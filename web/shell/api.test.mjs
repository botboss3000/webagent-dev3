// The shell's request helper: a failed CSRF token read is not kept for the page's life, and a
// write the server refuses for its token is sent once more with a freshly read token.
import test from 'node:test';
import assert from 'node:assert/strict';

const listeners = {};
globalThis.window = { addEventListener: (name, fn) => { listeners[name] = fn; } };
const replies = [];
const calls = [];
globalThis.fetch = async (url, init = {}) => {
  calls.push({ url, method: init.method || 'GET', token: init.headers?.['x-csrf-token'] });
  const next = replies.shift();
  if (next instanceof Error) throw next;
  return { ok: next.status < 400, status: next.status, json: async () => next.body };
};
const { api } = await import('./api.js');
const reset = () => { calls.length = 0; replies.length = 0; listeners['v3-csrf-changed']({ detail: { token: '' } }); };
const me = (token) => ({ status: 200, body: { csrf_token: token } });

test('a failed token read is forgotten, so the next write asks again', async () => {
  reset();
  replies.push(new Error('offline'), { status: 403, body: { error: 'Invalid request token' } }, me('fresh'), { status: 200, body: { ok: 1 } });
  // The first token read fails: the write goes out without one and is refused, then the token is
  // read again and the write repeated once.
  assert.deepEqual(await api('/thing', 'POST', {}), { ok: 1 });
  assert.deepEqual(calls.map((call) => [call.url, call.method, call.token]), [
    ['/api/v3/auth/me', 'GET', undefined],
    ['/api/v3/thing', 'POST', ''],
    ['/api/v3/auth/me', 'GET', undefined],
    ['/api/v3/thing', 'POST', 'fresh'],
  ]);
  // The good token is kept: the next write reads nothing first.
  calls.length = 0;
  replies.push({ status: 200, body: {} });
  await api('/other', 'PUT', {});
  assert.deepEqual(calls.map((call) => [call.url, call.token]), [['/api/v3/other', 'fresh']]);
});

test('an empty token answer is not cached either', async () => {
  reset();
  replies.push({ status: 401, body: {} }, { status: 200, body: {} });
  await api('/a', 'POST', {});
  replies.push(me('later'), { status: 200, body: {} });
  await api('/b', 'POST', {});
  assert.deepEqual(calls.map((call) => [call.url, call.token]), [
    ['/api/v3/auth/me', undefined], ['/api/v3/a', ''], ['/api/v3/auth/me', undefined], ['/api/v3/b', 'later'],
  ]);
});

test('only a CSRF refusal is retried, and only once', async () => {
  reset();
  listeners['v3-csrf-changed']({ detail: { token: 'stale' } });
  replies.push({ status: 403, body: { error: 'Invalid request token' } }, me('new'), { status: 403, body: { error: 'Invalid request token' } });
  await assert.rejects(api('/x', 'POST', {}), (error) => error.status === 403 && /Invalid request token/.test(error.message));
  assert.equal(calls.filter((call) => call.url === '/api/v3/x').length, 2);

  reset();
  listeners['v3-csrf-changed']({ detail: { token: 'good' } });
  replies.push({ status: 403, body: { error: 'Administrator only' } });
  await assert.rejects(api('/y', 'POST', {}), /Administrator only/);
  assert.equal(calls.length, 1, 'another 403 is not resent');

  reset();
  replies.push({ status: 403, body: { error: 'Invalid request token' } });
  await assert.rejects(api('/z'), /Invalid request token/);
  assert.equal(calls.length, 1, 'a read is never resent');
});
