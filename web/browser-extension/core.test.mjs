// The extension's own loop (core.js) against a stand-in for the browser and the app: no action is lost or
// done twice when the app can't be reached for a moment, a tab that is gone is told with the reason,
// and a failure names its cause.
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync} from 'node:fs';

// Another version than the code's would make it reload instead of working.
const {version} = JSON.parse(readFileSync(new URL('./manifest.chrome.json', import.meta.url)));
const listener = {addListener() {}};
const store = (data = {}) => ({data, get: async key => structuredClone(key == null ? data : {[key]: data[key]}),
  set: async more => { Object.assign(data, structuredClone(more)); }, remove: async key => { delete data[key]; }});
const LINK = {origin: 'https://app.test', secret: 's'};
const session = store(), local = store({link: LINK});
let tabs = new Map();
const open = (id, more = {}) => { tabs.set(id, {id, windowId: 1, groupId: 7, url: `https://site.test/${id}`, title: 'T' + id, ...more}); };
globalThis.chrome = {
  runtime: {id: 'x', lastError: null, getURL: path => 'x://' + path, getPlatformInfo() {}, reload() {}, onMessage: listener, onStartup: listener, onInstalled: listener,
    getManifest: () => ({version, content_scripts: [{matches: ['https://app.test/*']}]})},
  storage: {session, local},
  declarativeNetRequest: {updateSessionRules: async () => {}, getSessionRules: async () => []},
  alarms: {create() {}, onAlarm: listener},
  tabGroups: {get: async () => ({windowId: 1})},
  tabs: {group: async () => 7, ungroup: async () => {}, onCreated: listener, onUpdated: listener, onRemoved: listener, query: async () => [...tabs.values()],
    get: async id => { if (!tabs.has(id)) throw new Error('No tab with id'); return tabs.get(id); },
    remove: async id => { tabs.delete(id); }, update: async id => tabs.get(id)},
  windows: {onRemoved: listener},
};

// The app: gives each queued action once, notes what it is told, and fails as `fails` says ('' for a
// lost connection, a number for that status).
let queue = [], asked = [], fails = {}, done = null;
const reply = (status, body = {}) => ({ok: status < 400, status, json: async () => body});
globalThis.fetch = async (url, {body}) => {
  const path = url.split('/').at(-1);
  if (path === 'next') {
    const call = queue.shift();
    if (call) return reply(200, {call});
    done?.();
    return new Promise(() => {});
  }
  asked.push([path, JSON.parse(body)]);
  const fail = fails[path]?.shift();
  if (fail === '') throw new TypeError('Failed to fetch');
  return reply(fail || 200);
};
// Waits pass at once, and the loop's keep-alive does not hold this process.
const every = globalThis.setInterval;
globalThis.setInterval = (...args) => every(...args).unref();
const real = globalThis.setTimeout;
globalThis.setTimeout = (run, ms, ...rest) => real(run, 0, ...rest);

const acted = [];
const driver = {name: 'Chrome', init() {}, attach: async () => {}, overlay: async () => {}, detach: async id => { acted.push(['detach', id]); },
  loadError: async () => null, settle: async () => true, emulate: async () => {}};
const {start} = await import('./core.js');

// The loop waits in /next for good once its queue is empty, so every test restarts nothing: it hands
// over through `more`.
let more = null;
const plain = globalThis.fetch;
globalThis.fetch = async (url, options) => {
  if (url.endsWith('/next') && !queue.length) {
    done?.();
    await new Promise(resolve => { more = resolve; });
  }
  return plain(url, options);
};
async function calls(...list) {
  asked = []; acted.length = 0;
  queue = list.map((args, at) => ({id: 'c' + at, args, sites: ['site.test'], session: 'chat'}));
  const ended = new Promise(resolve => { done = resolve; });
  if (more) more(); else start(driver);
  await ended;
  return asked.filter(([path]) => path === 'result').map(([, body]) => body);
}
const state = async (current, ids = [1, 2, 3]) => {
  tabs = new Map(); ids.forEach(id => open(id));
  Object.assign(session.data, {group: 7, tabs: ids, current, gone: [], popups: []});
};

test('an action whose confirmation got no answer is asked for again and done once', async () => {
  await state(1); fails = {ack: ['', 503]};
  const [answer] = await calls({action: 'close', tab: 2});
  assert.deepEqual(answer, {id: 'c0', output: {closed: 2}});
  assert.equal(asked.filter(([path]) => path === 'ack').length, 3);
  assert.deepEqual(acted, [['detach', 2]], 'once');
});

test('an action nobody confirmed is not done, and the app hears that', async () => {
  await state(1); fails = {ack: ['', '', '', '', '']};
  const [answer, next] = await calls({action: 'close', tab: 2}, {action: 'tabs'});
  assert.deepEqual([answer.started, answer.kind], [false, 'extension_failed']);
  assert.match(answer.error, /not done/);
  assert.ok(tabs.has(2));
  assert.equal(next.output.tabs.length, 3, 'the loop goes on');
});

test('an action that was stopped meanwhile is not done', async () => {
  await state(1); fails = {ack: [409]};
  assert.deepEqual(await calls({action: 'close', tab: 2}), []);
  assert.ok(tabs.has(2) && asked.length === 1);
});

test('an outcome is told again until the app has it, and the action is not done again', async () => {
  await state(1); fails = {result: ['', 500, 503]};
  const answers = await calls({action: 'close', tab: 2});
  assert.equal(answers.length, 4);
  assert.equal(new Set(answers.map(answer => JSON.stringify(answer))).size, 1);
  assert.equal(acted.length, 1);
  await state(1); fails = {result: ['', 404]};
  assert.equal((await calls({action: 'close', tab: 2})).length, 2, 'it had the first one');
});

test('an outcome too large to send is told as that', async () => {
  await state(1); fails = {result: [413]};
  const [, answer] = await calls({action: 'tabs'});
  assert.deepEqual([answer.kind, answer.started], ['extension_too_large', false]);
});

test('the agent never goes on in another tab by itself when its own is gone', async () => {
  await state(2); fails = {}; tabs.delete(2);
  const [first, again, named, other] = await calls({action: 'close'}, {action: 'close'}, {action: 'close', tab: 2}, {action: 'close', tab: 3});
  for (const answer of [first, again]) {
    assert.deepEqual([answer.kind, answer.started], ['extension_no_tab', false]);
    assert.match(answer.error, /^Tab 2, where the agent last worked, is gone: it was closed/);
  }
  assert.match(named.error, /^Tab 2 is gone: it was closed/);
  assert.deepEqual(other.output, {closed: 3});
  await state(2); open(2, {groupId: -1});
  assert.match((await calls({action: 'close'}))[0].error, /took it out of the agent's tabs/);
});

test('after the agent closed its tab itself, the newest other one is next, as before', async () => {
  await state(2); fails = {};
  const answers = await calls({action: 'close'}, {action: 'close'});
  assert.deepEqual(answers.map(answer => answer.output), [{closed: 2}, {closed: 3}]);
});

test('a failure names its cause in one word', async () => {
  await state(1); fails = {};
  open(1, {url: 'https://other.test/'});
  const answers = await calls({action: 'read'}, {action: 'dance'}, {action: 'open', url: 'https://other.test/'}, {action: 'read', tab: 9});
  assert.deepEqual(answers.map(answer => answer.kind), ['extension_site', 'extension_arguments', 'extension_site', 'extension_no_tab']);
  session.data.paused = true;
  assert.equal((await calls({action: 'read'}))[0].kind, 'extension_taken_over');
  session.data.paused = false;
});
