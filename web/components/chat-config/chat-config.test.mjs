// The shared chat-config loader: request shape, revalidation (304 and changed), memory per
// (agent, profile), fallback on failure, seeded documents and theme resolution. `fetch` is a
// fake that behaves like the server route: an ETag per body and a 304-equivalent (the browser
// answers a 304 with the held body and the same ETag, so the page sees a 200).
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  AGENT_FILES, KEEP_PAIRS, SHARED_FILES, chatConfigUrl, clearChatConfig, loadChatConfig,
  refreshChatConfig, seedChatConfig, themed,
} from './chat-config.js';

const calls = [];
let served = {};
let failing = false;

globalThis.fetch = async (url, options = {}) => {
  calls.push({ url, cache: options.cache });
  if (failing) throw new Error('offline');
  const body = served[url];
  if (!body) return { ok: false, status: 404, headers: new Map(), json: async () => ({}) };
  return { ok: true, status: 200, headers: new Map([['etag', `"${JSON.stringify(body).length}-${body.tag || 0}"`]]), json: async () => body };
};
const reset = () => { clearChatConfig(); calls.length = 0; served = {}; failing = false; };
const quiet = (fn) => async (...args) => {
  const warn = console.warn;
  console.warn = () => {};
  try { return await fn(...args); } finally { console.warn = warn; }
};

test('the request names the file, the profile and, when there is one, the agent', () => {
  assert.equal(chatConfigUrl('chat-footer', { agent: 'a1', profile: 'mobile' }), '/config/web/chat/chat-footer.json?agent=a1&profile=mobile');
  assert.equal(chatConfigUrl('chat-shell.json', { profile: 'desktop' }), '/config/web/chat/chat-shell.json?profile=desktop');
  assert.equal(chatConfigUrl('chat-header.json', { agent: 'a b', profile: 'widget' }), '/config/web/chat/chat-header.json?agent=a+b&profile=widget');
});

test('a read asks the browser to revalidate and then stays in memory', async () => {
  reset();
  const url = chatConfigUrl('chat-footer.json', { agent: 'a1', profile: 'desktop' });
  served[url] = { surface: { fill: 'accent' } };
  assert.deepEqual(await loadChatConfig('chat-footer.json', { agent: 'a1', profile: 'desktop' }), { surface: { fill: 'accent' } });
  assert.equal(calls[0].cache, 'no-cache');
  await loadChatConfig('chat-footer.json', { agent: 'a1', profile: 'desktop' });
  assert.equal(calls.length, 1, 'the second read is served from memory');
});

test('the cache key is (agent, profile, file): neighbours do not share an entry', async () => {
  reset();
  for (const [agent, profile, fill] of [['a1', 'desktop', 'one'], ['a2', 'desktop', 'two'], ['a1', 'mobile', 'three']]) {
    served[chatConfigUrl('chat-messages.json', { agent, profile })] = { user: { surface: { fill } } };
  }
  const fills = [];
  for (const [agent, profile] of [['a1', 'desktop'], ['a2', 'desktop'], ['a1', 'mobile'], ['a1', 'desktop']]) {
    fills.push((await loadChatConfig('chat-messages.json', { agent, profile })).user.surface.fill);
  }
  assert.deepEqual(fills, ['one', 'two', 'three', 'one']);
  assert.equal(calls.length, 3);
});

test('revalidation: an unchanged file (the 304 path) reports no change, a new ETag reports one', async () => {
  reset();
  const url = chatConfigUrl('chat-header.json', { agent: 'a1', profile: 'desktop' });
  served[url] = { rows: [], tag: 1 };
  assert.equal(await refreshChatConfig({ agent: 'a1', profile: 'desktop', files: ['chat-header.json'] }), false, 'the first load is not a change');
  assert.equal(await refreshChatConfig({ agent: 'a1', profile: 'desktop', files: ['chat-header.json'] }), false, '304: same ETag');
  assert.equal(calls.length, 2);
  assert.ok(calls.every((call) => call.cache === 'no-cache'));
  served[url] = { rows: [], tag: 2 };
  assert.equal(await refreshChatConfig({ agent: 'a1', profile: 'desktop', files: ['chat-header.json'] }), true);
  assert.equal((await loadChatConfig('chat-header.json', { agent: 'a1', profile: 'desktop' })).tag, 2);
});

test('the same request in flight is asked once', async () => {
  reset();
  const url = chatConfigUrl('chat-scroll.json', { profile: 'mobile' });
  served[url] = { transcript_window: { messages_above: 20 } };
  const [one, two] = await Promise.all([
    loadChatConfig('chat-scroll.json', { profile: 'mobile' }),
    loadChatConfig('chat-scroll.json', { profile: 'mobile' }),
  ]);
  assert.equal(one, two);
  assert.equal(calls.length, 1);
});

test('fallback: a failed fetch uses the caller\'s fallback, is not remembered and logs once', quiet(async () => {
  reset();
  failing = true;
  const fallback = { idle: { rows: {} } };
  assert.equal(await loadChatConfig('chat-footer.json', { agent: 'a1', profile: 'desktop', fallback }), fallback);
  assert.deepEqual(await loadChatConfig('chat-footer.json', { agent: 'a1', profile: 'desktop' }), {}, 'an empty document without a fallback');
  failing = false;
  served[chatConfigUrl('chat-footer.json', { agent: 'a1', profile: 'desktop' })] = { surface: { fill: 'tint' } };
  assert.equal((await loadChatConfig('chat-footer.json', { agent: 'a1', profile: 'desktop', fallback })).surface.fill, 'tint', 'the next read tries again');
}));

test('a failed revalidation keeps the last known document', quiet(async () => {
  reset();
  const url = chatConfigUrl('chat-footer.json', { agent: 'a1', profile: 'desktop' });
  served[url] = { surface: { fill: 'tint' } };
  await loadChatConfig('chat-footer.json', { agent: 'a1', profile: 'desktop' });
  failing = true;
  const kept = await loadChatConfig('chat-footer.json', { agent: 'a1', profile: 'desktop', fresh: true, fallback: { surface: {} } });
  assert.equal(kept.surface.fill, 'tint');
}));

test('a non-object answer is a failure, not a document', quiet(async () => {
  reset();
  const url = chatConfigUrl('chat-footer.json', { profile: 'desktop' });
  served[url] = [1, 2];
  assert.deepEqual(await loadChatConfig('chat-footer.json', { profile: 'desktop' }), {});
}));

test('only the last few pairs stay in memory; the oldest is asked again', async () => {
  reset();
  for (let i = 0; i <= KEEP_PAIRS; i += 1) served[chatConfigUrl('chat-shell.json', { agent: `a${i}`, profile: 'desktop' })] = { n: i };
  for (let i = 0; i <= KEEP_PAIRS; i += 1) await loadChatConfig('chat-shell.json', { agent: `a${i}`, profile: 'desktop' });
  const before = calls.length;
  await loadChatConfig('chat-shell.json', { agent: `a${KEEP_PAIRS}`, profile: 'desktop' });
  assert.equal(calls.length, before, 'the newest is held');
  await loadChatConfig('chat-shell.json', { agent: 'a0', profile: 'desktop' });
  assert.equal(calls.length, before + 1, 'the oldest was dropped');
});

test('seeded documents are never fetched, shared files are seeded for the agent-less read too', async () => {
  reset();
  seedChatConfig({ agent: 'a1', profile: 'widget', docs: { 'chat-footer.json': { n: 1 }, 'chat-session.json': { n: 2 }, 'chat-header.json': 'not a document' } });
  assert.deepEqual(await loadChatConfig('chat-footer.json', { agent: 'a1', profile: 'widget', fresh: true }), { n: 1 });
  assert.deepEqual(await loadChatConfig('chat-session.json', { profile: 'widget' }), { n: 2 });
  assert.equal(calls.length, 0);
  assert.equal(await refreshChatConfig({ agent: 'a1', profile: 'widget', files: ['chat-footer.json'] }), false);
});

test('the files an agent may restyle and the shared ones do not overlap', () => {
  assert.deepEqual(AGENT_FILES.filter((file) => SHARED_FILES.includes(file)), []);
});

test('theme resolution: a { light, dark } pair follows the theme, $none paints nothing, the rest is kept', () => {
  const doc = {
    window: { background: { light: '#ffffff', dark: '#101828' }, radius: null, theme: 'dark', width: 440 },
    launcher: { accent: { dark: '#4f46e5' }, corner_buttons: { top_left: { enabled: true } }, shape: { $none: true } },
    list: [{ light: 'a', dark: 'b' }, 3],
  };
  const dark = themed(doc, false);
  assert.equal(dark.window.background, '#101828');
  assert.equal(dark.window.radius, null);
  assert.equal(dark.window.width, 440);
  assert.equal(dark.launcher.accent, '#4f46e5');
  assert.equal(dark.launcher.shape, null);
  assert.deepEqual(dark.list, ['b', 3]);
  assert.equal(dark.launcher.corner_buttons.top_left.enabled, true);
  const light = themed(doc, true);
  assert.equal(light.window.background, '#ffffff');
  assert.equal(light.launcher.accent, undefined, 'a pair missing the active side is unset');
  assert.deepEqual(doc.window.background, { light: '#ffffff', dark: '#101828' }, 'the input is not changed');
});
