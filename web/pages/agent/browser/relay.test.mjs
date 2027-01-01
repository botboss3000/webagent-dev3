// The browser's way out (relay.js) and its files (files.js), with a made-up app server.
import test from 'node:test';
import assert from 'node:assert/strict';
import { gzipSync } from 'node:zlib';
import { createRelay } from './relay.js';
import { fileName, handOver, safeName } from './files.js';

const frame = (about, body = '') => {
  const text = Buffer.from(JSON.stringify(about));
  const length = Buffer.alloc(4);
  length.writeUInt32BE(text.length);
  return Buffer.concat([length, text, Buffer.from(body)]);
};

/** A relay whose app server accepts `state.token` and answers `state.answer`. */
function made(options = {}) {
  const state = { token: 'one', answer: frame({ status: 200, headers: [] }), asked: [], tokenReads: 0, refused: 0, visits: [] };
  globalThis.fetch = async (path, { headers, body } = {}) => {
    if (path === '/api/v3/auth/me') { state.tokenReads++; return Response.json({ csrf_token: state.token }); }
    if (headers['x-csrf-token'] !== state.token || state.off) return new Response('{}', { status: 403 });
    const length = Buffer.from(body).readUInt32BE(0);
    state.asked.push({ agent: headers['x-browser-agent'], ...JSON.parse(Buffer.from(body).subarray(4, 4 + length)), body: Buffer.from(body).subarray(4 + length).toString() });
    return new Response(state.answer);
  };
  const relay = createRelay({
    agent: 'helper', log() {}, onRefused: () => { state.refused++; },
    onVisit: (url, headers) => { state.visits.push(url); return Boolean(fileName(url, headers)); },
    ...options,
  });
  return { state, relay };
}
const VISIT = [['upgrade-insecure-requests', '1'], ['user-agent', 'tinybrowser']];

test('a request carries its agent, headers and body, and the answer is unpacked', async () => {
  const { state, relay } = made();
  state.answer = frame({ status: 200, headers: [['content-encoding', 'gzip'], ['set-cookie', 'a=1'], ['bad name', 'x']] }, gzipSync('hello'));
  const answer = await relay.fetch('https://site.example/a', { method: 'POST', headers: { 'x-a': 'b' }, body: 'sent' });
  assert.equal(await answer.text(), 'hello');
  assert.equal(answer.headers.get('set-cookie'), 'a=1');
  assert.equal(answer.headers.has('content-encoding'), false);
  const [{ agent, method, url, headers, body, encodings }] = state.asked;
  assert.deepEqual([agent, method, url, headers, body], ['helper', 'POST', 'https://site.example/a', [['x-a', 'b']], 'sent']);
  assert.match(encodings, /gzip/);
  assert.deepEqual(state.visits, [], 'not a visit');
});

test('a token changed elsewhere is read again; after a real refusal it is not read over and over', async () => {
  const { state, relay } = made();
  await relay.fetch('https://site.example/');
  state.token = 'two';
  await relay.fetch('https://site.example/');
  assert.deepEqual([state.asked.length, state.tokenReads, state.refused], [2, 2, 0]);
  state.off = true;
  for (let i = 0; i < 5; i++) await assert.rejects(relay.fetch('https://site.example/'), /refused/);
  assert.equal(state.tokenReads, 3);
  assert.equal(state.refused, 5);
});

test('a visit is remembered with its status or its problem', async () => {
  const { state, relay } = made();
  state.answer = frame({ status: 403, headers: [] }, 'no');
  assert.equal((await relay.fetch('https://site.example/a#part', { headers: VISIT })).status, 403);
  assert.deepEqual(relay.visited('https://site.example/a'), { method: 'GET', status: 403, problem: '' });
  state.answer = frame({ error: 'dns' });
  await assert.rejects(relay.fetch('https://gone.example/', { headers: VISIT }));
  assert.equal(relay.visited('https://gone.example/').problem, 'dns');
});

test('a visit that answers with a file leaves the page that is showing', async () => {
  const { state, relay } = made();
  state.answer = frame({ status: 200, headers: [['content-disposition', 'attachment; filename="a.pdf"']] }, 'DATA');
  const answer = await relay.fetch('https://site.example/get', { headers: VISIT });
  assert.equal(answer.status, 204);
});

test('a visit that may not be sent is not sent, and a redirect names the visit that led to it', async () => {
  const asked = [];
  const { state, relay } = made({ mayVisit: async (url, from) => { asked.push([url, from]); return url.includes('away') ? null : { frame: url.endsWith('/next') }; }, chats: () => ['c1'] });
  state.answer = frame({ status: 302, headers: [['location', '/next']] });
  await relay.fetch('https://site.example/a', { headers: VISIT });
  await relay.fetch('https://site.example/next', { headers: VISIT });
  await relay.fetch('https://site.example/next', { headers: VISIT });
  assert.equal((await relay.fetch('https://away.example/', { headers: VISIT })).status, 204);
  await relay.fetch('https://away.example/picture.png');
  assert.deepEqual(asked, [['https://site.example/a', undefined], ['https://site.example/next', 'https://site.example/a'], ['https://site.example/next', 'https://site.example/next'], ['https://away.example/', undefined]]);
  assert.deepEqual(state.asked.map(({ url }) => url), ['https://site.example/a', 'https://site.example/next', 'https://site.example/next', 'https://away.example/picture.png'], 'a file of the page is no visit');
  // The server checks once more, by the chats whose sites count and whether it is a part of a page.
  assert.deepEqual(state.asked.map(({ frame, chats }) => [frame, chats]), [[false, ['c1']], [true, ['c1']], [true, ['c1']], [undefined, ['c1']]]);
  let told = 0;
  const other = made({ onNotAllowed: () => { told++; } });
  other.state.answer = frame({ error: 'not_allowed' });
  await assert.rejects(other.relay.fetch('https://site.example/a', { headers: VISIT }), /not_allowed/);
  assert.deepEqual([told, other.relay.visited('https://site.example/a').problem], [1, 'not_allowed']);
});

test('file names are safe and only files are files', () => {
  const name = (headers, url = 'https://site.example/dir/report.zip') => fileName(url, new Headers(headers));
  assert.equal(name({ 'content-type': 'text/html' }), '');
  assert.equal(name({}), '');
  assert.equal(name({ 'content-type': 'application/zip' }), 'report.zip');
  assert.equal(name({ 'content-type': 'text/html', 'content-disposition': "attachment; filename*=UTF-8''na%C3%AFve.txt" }), 'naïve.txt');
  assert.equal(name({ 'content-disposition': 'attachment; filename="../../x\\y.sh"' }), '_.._x_y.sh');
  assert.equal(safeName('a\u202egpj.exe'), 'a_gpj.exe');
  assert.equal(safeName('...'), 'download');
});

test('a page hands over at most five files in ten seconds', () => {
  const file = JSON.stringify({ name: 'made.txt', data: Buffer.from('made here').toString('base64') });
  assert.equal(handOver('not json'), null);
  const got = Array.from({ length: 6 }, () => handOver(file)).filter(Boolean);
  assert.equal(got.length, 4);
  assert.equal(Buffer.from(got[0].bytes).toString(), 'made here');
});

test('a page with many files asks for a few at a time, and an opened page goes first', async () => {
  const { relay } = made();
  await relay.fetch('https://site.example/');
  const waiting = [];
  const asked = [];
  globalThis.fetch = (path, { body }) => new Promise((done) => {
    const length = Buffer.from(body).readUInt32BE(0);
    asked.push(JSON.parse(Buffer.from(body).subarray(4, 4 + length)).url);
    waiting.push(() => done(new Response(frame({ status: 200, headers: [] }))));
  });
  const settled = () => new Promise((done) => { setTimeout(done, 20); });
  const files = Array.from({ length: 60 }, (_, at) => relay.fetch('https://site.example/' + at));
  await settled();
  assert.equal(asked.length, 24);
  const stop = new AbortController();
  const dropped = relay.fetch('https://site.example/dropped', { signal: stop.signal });
  const page = relay.fetch('https://site.example/page', { headers: VISIT });
  await settled();
  stop.abort();
  await assert.rejects(dropped);
  waiting.shift()();
  await settled();
  assert.equal(asked[24], 'https://site.example/page');
  while (waiting.length) { waiting.shift()(); await settled(); }
  await Promise.all([...files, page]);
  assert.equal(asked.length, 61);
  assert.ok(!asked.includes('https://site.example/dropped'));
});

test('in the chat on a website each request carries that chat’s sign-in, and the next one once it has run out', async () => {
  const seen = [];
  let good = 'first';
  const used = [];
  const signIn = { token: 'first', renew: async (old) => { used.push(old); return good; } };
  const { relay } = made({ signIn });
  globalThis.fetch = async (path, { headers, credentials } = {}) => {
    seen.push([path, headers?.authorization, headers?.['x-csrf-token'], credentials]);
    return headers.authorization === 'Bearer ' + good ? new Response(frame({ status: 200, headers: [] }, 'yes')) : new Response('{}', { status: 401 });
  };
  await relay.fetch('https://site.example/');
  good = 'second';
  assert.equal(await (await relay.fetch('https://site.example/b')).text(), 'yes');
  assert.deepEqual(used, ['first']);
  assert.deepEqual(seen.map(([path, bearer]) => [path, bearer]), [['/api/v3/browser/page/hop', 'Bearer first'], ['/api/v3/browser/page/hop', 'Bearer first'], ['/api/v3/browser/page/hop', 'Bearer second']]);
  assert.ok(seen.every(([, , csrf]) => csrf === undefined), 'the app’s own sign-in is not touched');
  assert.equal(seen.some(([path]) => path.includes('auth/me')), false);
});

test('every request names the chats whose sites count, and only a refused visit reads the rules again', async () => {
  let outdated = 0;
  const heard = [];
  const { state, relay } = made({ chats: () => ['c1'], onNotAllowed: () => { outdated++; }, onAsk: (url) => heard.push(url) });
  await relay.fetch('https://site.example/a.js');
  await relay.fetch('https://site.example/', { headers: VISIT });
  assert.deepEqual(state.asked.map(({ chats, frame }) => [chats, frame]), [[['c1'], undefined], [['c1'], false]]);
  state.answer = frame({ error: 'not_allowed' });
  await assert.rejects(relay.fetch('https://cdn.example/a.js'), /not_allowed/);
  assert.equal(outdated, 0);
  await assert.rejects(relay.fetch('https://other.example/', { headers: VISIT }), /not_allowed/);
  assert.equal(outdated, 1);
  assert.equal(heard.length, 4);
});
